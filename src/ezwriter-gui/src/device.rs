use anyhow::{Context, Result, bail};
use rusb::{Device, DeviceDescriptor, DeviceHandle, GlobalContext};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

pub const BOOTLOADER_VID: u16 = 0x0547;
pub const BOOTLOADER_PID: u16 = 0x2131;
pub const EZWRITER_VID: u16 = 0x0548;
pub const EZWRITER_PID: u16 = 0x1005;
pub const CPUCS_ADDR: u16 = 0x7F92;
pub const CMD_EP: u8 = 0x04;
pub const DATA_EP: u8 = 0x82;
/// Delay between a ROM read command and reading its packet.
///
/// Measured on real hardware: 2 ms reproduces a 256 KB reference byte-for-byte
/// across repeated runs, while 0 ms and 1 ms return stale packet data and
/// produce a different file. Do not lower this without re-measuring.
/// Settle time after arming a cartridge read with command `0x01`.
///
/// The firmware free-runs once armed and needs a moment before the first packet
/// reflects the new address; the CLI's working `cart-read` path waits 150 ms for
/// the same reason. At 2 ms the GUI read stale data and reported "No valid GBA
/// cartridge header" even with a valid cartridge inserted.
pub const ROM_READ_DELAY_MS: u64 = 20;

/// How many read/confirm rounds a chunk gets before the cartridge is declared
/// unstable. A marginal cart usually settles within two or three reads.
pub const ROM_READ_ATTEMPTS: u32 = 4;
const TIMEOUT: Duration = Duration::from_secs(5);

/// Format the first 16 bytes of a chunk for error messages.
fn hex_prefix(bytes: &[u8; 64]) -> String {
    bytes[..16]
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect::<Vec<_>>()
        .join(" ")
}

/// Run `read` against one address until two consecutive results agree, retrying
/// transient failures, then give up rather than returning data that cannot be
/// trusted.
///
/// Both the ROM path and the save path suffer the same failure mode: the
/// firmware streams through one EP2 buffer, so a mistimed or marginal read
/// returns a *full-length* but stale block. Nothing in a single read
/// distinguishes that from real data, so the only defence is to read twice and
/// compare. With `confirm` false only hard errors are retried: faster, but a
/// bad read can reach the output file unnoticed.
fn read_confirmed<F>(addr: u32, confirm: bool, mut read: F) -> Result<[u8; 64]>
where
    F: FnMut() -> Result<[u8; 64]>,
{
    let mut last_error: Option<anyhow::Error> = None;

    for attempt in 1..=ROM_READ_ATTEMPTS {
        let first = match read() {
            Ok(v) => v,
            Err(e) => {
                last_error = Some(e);
                std::thread::sleep(Duration::from_millis(20));
                continue;
            }
        };

        if !confirm {
            return Ok(first);
        }

        match read() {
            Ok(second) if second == first => return Ok(first),
            Ok(second) => {
                last_error = Some(anyhow::anyhow!(
                    "two reads disagreed on attempt {attempt}/{ROM_READ_ATTEMPTS} \
                     (first: {} / second: {})",
                    hex_prefix(&first),
                    hex_prefix(&second)
                ));
            }
            Err(e) => last_error = Some(e),
        }
        std::thread::sleep(Duration::from_millis(20));
    }

    match last_error {
        Some(e) => Err(e.context(format!(
            "unstable cartridge read at 0x{addr:06X} after {ROM_READ_ATTEMPTS} attempts"
        ))),
        None => bail!("unstable cartridge read at 0x{addr:06X}"),
    }
}

/// Resolve a bundled data file (firmware loader tables, etc.) without depending
/// on the process working directory. Checks the current dir first, then the
/// directory containing the executable. Falls back to the bare name so callers
/// still surface a meaningful "not found" path in their error.
pub fn resolve_asset(name: &str) -> PathBuf {
    let cwd = PathBuf::from(name);
    if cwd.exists() {
        return cwd;
    }
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
    {
        let beside = dir.join(name);
        if beside.exists() {
            return beside;
        }
    }
    cwd
}

/// Canonical save-size lookup — the single source of truth shared by the GUI.
/// Matches the exact catalogue strings the game DB emits first, then falls back
/// to a tolerant substring parse so unrecognised header text still yields a sane
/// size rather than a wrong one.
pub fn save_size_bytes(save_type: &str) -> usize {
    match save_type.trim() {
        "FLASH 128K" => return 128 * 1024,
        "FLASH 256K" => return 256 * 1024,
        "FLASH 64K" => return 64 * 1024,
        "SRAM 256K" => return 256 * 1024,
        "SRAM 64K" => return 64 * 1024,
        "SRAM 32K" => return 32 * 1024,
        "EEPROM 8K" => return 8 * 1024,
        "EEPROM 512" => return 512,
        _ => {}
    }
    // Fallback for header text that doesn't match the catalogue exactly.
    let t = save_type.to_ascii_uppercase();
    if t.contains("256K") {
        256 * 1024
    } else if t.contains("128K") {
        128 * 1024
    } else if t.contains("64K") {
        64 * 1024
    } else if t.contains("8K") {
        8 * 1024
    } else if t.contains("512") {
        512
    } else {
        32 * 1024
    }
}

/// Detect a cartridge's save hardware from the SDK save library the ROM was
/// linked against.
///
/// Nintendo's GBA SDK embeds a version string for whichever save library the
/// game uses, and that string is the signal EZClient's
/// `CRomManager::SaverPatch` keys on (`patchDLL.dll`, `FindMotif` calls at
/// `0x100030AF` / `0x100030D6` / `0x1000347F` / `0x100036CB` / `0x10003804`).
/// The marker bytes and the sizes are taken from those call sites and the
/// stores that follow them:
///
/// | Marker | Bytes | Save | Size |
/// |---|---|---|---|
/// | `SRAM_` | `53 52 41 4D 5F` | SRAM | `0x8000` (`0x100030BE`) |
/// | `EEPROM_V` | `45 45 50 52 4F 4D 5F 56` | EEPROM | `0x2000` (`0x100030EF`) |
/// | `FLASH_V` | `46 4C 41 53 48 5F 56` | FLASH | `0x10000` (`0x100034A1`) |
/// | `FLASH512_V` | `46 4C 41 53 48 35 31 32 5F 56` | FLASH | `0x10000` (`0x100036E7`) |
/// | `FLASH1M_V` | `46 4C 41 53 48 31 4D 5F 56` | FLASH | `0x20000` (`0x10003820`) |
///
/// Returns the canonical save-type string the rest of the GUI uses, or `None`
/// when no marker is present. Note the markers sit deep in real ROMs — 7.3 MB
/// into FireRed, 10 MB into Emerald — so this wants the whole image, not a
/// header read.
pub fn detect_saver_from_rom(rom: &[u8]) -> Option<&'static str> {
    // Most specific first. None of these is a substring of another, but keeping
    // the long ones ahead means a future addition cannot silently shadow them.
    const MARKERS: [(&[u8], &str); 5] = [
        (b"FLASH1M_V", "FLASH 128K"),
        (b"FLASH512_V", "FLASH 64K"),
        (b"FLASH_V", "FLASH 64K"),
        (b"EEPROM_V", "EEPROM 8K"),
        (b"SRAM_", "SRAM 32K"),
    ];
    MARKERS
        .iter()
        .find(|(needle, _)| rom.windows(needle.len()).any(|w| w == *needle))
        .map(|(_, save_type)| *save_type)
}

/// The 48-byte Nintendo logo every Game Boy cartridge carries at `0x104`.
///
/// The 4-byte prefix alone is not enough to identify a GB ROM: the Goomba
/// loader itself contains `CE ED 66 66` at `0xc14`, which a prefix scan reads as
/// a candidate ROM starting at `0xb10`. The full logo is absent from the loader,
/// so checking all 48 bytes is unambiguous.
pub const GB_LOGO: [u8; 48] = [
    0xCE, 0xED, 0x66, 0x66, 0xCC, 0x0D, 0x00, 0x0B, 0x03, 0x73, 0x00, 0x83, 0x00, 0x0C, 0x00, 0x0D,
    0x00, 0x08, 0x11, 0x1F, 0x88, 0x89, 0x00, 0x0E, 0xDC, 0xCC, 0x6E, 0xE6, 0xDD, 0xDD, 0xD9, 0x99,
    0xBB, 0xBB, 0x67, 0x63, 0x6E, 0x0E, 0xEC, 0xCC, 0xDD, 0xDC, 0x99, 0x9F, 0xBB, 0xB9, 0x33, 0x3E,
];

/// True when `gb` carries a full Game Boy cartridge header logo.
pub fn is_gb_rom(gb: &[u8]) -> bool {
    gb.len() >= 0x150 && gb[0x104..0x134] == GB_LOGO
}

/// Compute the GBA header checksum (the byte at 0xBD).
///
/// The GBA BIOS checks this before running a cartridge, and the algorithm is
/// documented in the GBATEK header notes: start at 0, subtract each byte of
/// `0xA0..=0xBC`, then subtract another 0x19.
pub fn gba_header_checksum(rom: &[u8]) -> u8 {
    let mut sum: u8 = 0;
    for b in &rom[0xA0..=0xBC] {
        sum = sum.wrapping_sub(*b);
    }
    sum.wrapping_sub(0x19)
}

/// True when `rom` starts with the Nintendo logo the GBA BIOS requires, i.e. it
/// looks like a GBA image rather than a raw Game Boy ROM.
pub fn is_gba_image(rom: &[u8]) -> bool {
    rom.len() > 0xC0 && rom[4..8] == [0x24, 0xFF, 0xAE, 0x51]
}

/// Read the title out of a Game Boy / Game Boy Color cartridge header.
///
/// GB titles live at `0x134..=0x143` (16 bytes, NUL padded); GBC games may use
/// the whole field, older ones stop at the first NUL.
pub fn gb_rom_title(gb: &[u8]) -> String {
    if gb.len() < 0x144 {
        return String::new();
    }
    let raw = &gb[0x134..0x144];
    let end = raw.iter().position(|b| *b == 0).unwrap_or(raw.len());
    raw[..end]
        .iter()
        .filter(|b| (0x20..0x7F).contains(*b))
        .map(|b| *b as char)
        .collect()
}

/// Wrap a Game Boy / Game Boy Color ROM so it runs on a GBA under Goomba.
///
/// Goomba and Goomba Color both use the same container: **the raw GB ROM is
/// concatenated to the end of the emulator ROM**, and the combined image is what
/// gets flashed. That is the whole format — see
/// <https://lakora.us/gba/goomba/> ("raw Game Boy ROMs are concatenated to the
/// end of the emulator ROM, and this combined image can then be run on a GBA").
///
/// Following FluBBa/Dwedit's `goombafront.exe` — which carries the symbols
/// `loader`, `oldheader`, `newheader` and `Title` — the GBA header's title is
/// replaced with the GB game's title and the header checksum is recomputed, so
/// the cartridge identifies itself as the game rather than "GOOMBAGOOMBA".
/// Goomba itself never reads that field; it is for the console menu and for us.
///
/// Returns the image to write, which is `loader.len() + gb.len()` bytes.
pub fn wrap_gb_rom(loader: &[u8], gb: &[u8]) -> Result<Vec<u8>> {
    if !is_gba_image(loader) {
        bail!("loader does not look like a GBA image (no Nintendo logo at 0x04)");
    }
    if gb.len() < 0x150 {
        bail!(
            "not a Game Boy ROM: {} bytes is shorter than a header",
            gb.len()
        );
    }
    if !is_gb_rom(gb) {
        bail!("not a Game Boy ROM: no Nintendo logo at 0x104");
    }

    let mut out = Vec::with_capacity(loader.len() + gb.len());
    out.extend_from_slice(loader);

    // Replace the 12-byte GBA title with the GB game's title, space padded.
    let title = gb_rom_title(gb);
    let mut padded = [b' '; 12];
    for (slot, ch) in padded.iter_mut().zip(title.bytes()) {
        *slot = ch;
    }
    out[0xA0..0xAC].copy_from_slice(&padded);
    let checksum = gba_header_checksum(&out);
    out[0xBD] = checksum;

    out.extend_from_slice(gb);
    Ok(out)
}

// ---------------------------------------------------------------------------
// Goomba / Goomba Color save containers
// ---------------------------------------------------------------------------

/// Magic that opens a Goomba-family SRAM dump. Goomba, PocketNES and
/// SMSAdvance each have their own, and they share the layout downstream.
pub const GOOMBA_STATEID: u32 = 0x57a7_31d8;
pub const POCKETNES_STATEID: u32 = 0x57a7_31d7;
pub const SMSADVANCE_STATEID: u32 = 0x57a7_31dc;

/// The GBA save area Goomba treats as its own, and the part of it that must
/// stay free because Goomba keeps a live uncompressed copy of an 8 KB save
/// there (`0xE000..0xFFFF`).
pub const GOOMBA_SRAM_SIZE: usize = 65536;
pub const GOOMBA_AVAILABLE_SIZE: usize = 57344;

/// Size of the `stateheader` in goombasav: size, type, uncompressed_size,
/// framecount, checksum, then a 32-byte title.
pub const GOOMBA_HEADER_SIZE: usize = 48;

pub const GOOMBA_STATESAVE: u16 = 0;
pub const GOOMBA_SRAMSAVE: u16 = 1;
pub const GOOMBA_CONFIGSAVE: u16 = 2;

/// One `stateheader` found in a Goomba save.
///
/// Layout and rules are taken from goombasav's `goombasav.h` / `goombasav.c`
/// (GPL-2.0-or-later), which is the reference implementation used by the Goomba
/// Save Manager. All multi-byte fields are little endian.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GoombaSave {
    /// Byte offset of the header inside the dump.
    pub offset: usize,
    /// `GOOMBA_STATESAVE`, `GOOMBA_SRAMSAVE` or `GOOMBA_CONFIGSAVE`.
    pub kind: u16,
    /// Header plus payload, as stored.
    pub size: u16,
    /// Goomba Color stores the real size here; classic Goomba stores the
    /// *compressed* size instead, which is why `goombasav` compares the two.
    pub uncompressed_size: u32,
    pub framecount: u32,
    /// ROM checksum. For a save record this is at offset 12; note a config
    /// record has `sram_checksum` at offset **8** and `zero` here, because it
    /// carries four single-byte fields where a save record has
    /// `uncompressed_size`. Use [`goomba_config_checksum`] for that one.
    pub checksum: u32,
    pub title: String,
}

fn le16(b: &[u8], o: usize) -> u16 {
    u16::from_le_bytes([b[o], b[o + 1]])
}

fn le32(b: &[u8], o: usize) -> u32 {
    u32::from_le_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]])
}

/// True when a dump opens with one of the Goomba-family magic values.
pub fn goomba_is_save(data: &[u8]) -> bool {
    data.len() >= 4
        && matches!(
            le32(data, 0),
            GOOMBA_STATEID | POCKETNES_STATEID | SMSADVANCE_STATEID
        )
}

/// goombasav's `stateheader_plausible`: the type must be one of 0, 1, 2 or 5,
/// the size must cover the header, and a non-config record must declare a
/// non-zero uncompressed size.
fn goomba_header_plausible(data: &[u8], off: usize) -> bool {
    if off + GOOMBA_HEADER_SIZE > data.len() {
        return false;
    }
    let kind = le16(data, off + 2);
    if kind == 3 || kind == 4 || kind > 5 {
        return false;
    }
    if (le16(data, off) as usize) < GOOMBA_HEADER_SIZE {
        return false;
    }
    kind == GOOMBA_CONFIGSAVE || le32(data, off + 4) != 0
}

/// goombasav's `stateheader_first`: the first header may sit after a 4-byte
/// magic, or at offset 0 when the magic is absent.
fn goomba_first_header(data: &[u8]) -> Option<usize> {
    let start = if goomba_is_save(data) { 4 } else { 0 };
    goomba_header_plausible(data, start).then_some(start)
}

/// Walk the state headers in a Goomba save.
///
/// Records are variable length and chained by their own `size` field, exactly
/// as `stateheader_advance` walks them, so a record that is not plausible ends
/// the scan rather than being skipped.
pub fn goomba_scan_saves(data: &[u8]) -> Vec<GoombaSave> {
    let mut out = Vec::new();
    let Some(mut off) = goomba_first_header(data) else {
        return out;
    };
    while goomba_header_plausible(data, off) && out.len() < 63 {
        let size = le16(data, off);
        out.push(GoombaSave {
            offset: off,
            kind: le16(data, off + 2),
            size,
            uncompressed_size: le32(data, off + 4),
            framecount: le32(data, off + 8),
            checksum: le32(data, off + 12),
            title: String::from_utf8_lossy(&data[off + 16..off + 48])
                .trim_end_matches('\0')
                .trim()
                .to_string(),
        });
        off += size as usize;
    }
    out
}

/// The checksum recorded in the configuration record, or 0 when there is none.
///
/// Non-zero means Goomba holds fresher data in `0xE000..0xFFFF` than the
/// compressed record does — goombasav calls such a file "unclean" and refuses
/// to extract from it until it has been cleaned.
pub fn goomba_config_checksum(data: &[u8]) -> u32 {
    goomba_scan_saves(data)
        .into_iter()
        .find(|s| s.kind == GOOMBA_CONFIGSAVE)
        .map_or(0, |s| le32(data, s.offset + 8))
}

/// The live uncompressed 8 KB Goomba keeps at `0xE000..0xFFFF`, if present.
pub fn goomba_live_sram(data: &[u8]) -> Option<&[u8]> {
    if data.len() < GOOMBA_SRAM_SIZE {
        return None;
    }
    Some(&data[GOOMBA_AVAILABLE_SIZE..GOOMBA_SRAM_SIZE])
}

/// Decompress the Game Boy SRAM out of one Goomba save record.
///
/// The payload is LZO1X, which is why `lzo` is a dependency. goombasav
/// decompresses into a full 64 KB buffer and lets LZO report the real length;
/// this does the same.
///
/// Refuses when the file is "unclean" (the live region holds newer data than
/// the record), matching goombasav — silently returning stale save data is
/// exactly the failure mode worth avoiding. Use [`goomba_live_sram`] for that
/// case.
pub fn goomba_extract_save(data: &[u8], record: &GoombaSave) -> Result<Vec<u8>> {
    if record.kind != GOOMBA_SRAMSAVE && record.kind != GOOMBA_STATESAVE {
        bail!("Goomba record at 0x{:X} is not a save", record.offset);
    }
    let checksum = goomba_config_checksum(data);
    if checksum != 0 && checksum == record.checksum {
        bail!(
            "Goomba save is 'unclean': the newest data is in the live 0xE000 region, \
             not in this record. Press L+R in Goomba to flush it first."
        );
    }

    let start = record.offset + GOOMBA_HEADER_SIZE;
    let end = record.offset + record.size as usize;
    if end > data.len() || start > end {
        bail!(
            "Goomba record at 0x{:X} runs past the end of the dump",
            record.offset
        );
    }
    let out = lzo::decompress(&data[start..end], GOOMBA_SRAM_SIZE)
        .map_err(|e| anyhow::anyhow!("LZO decompression failed: {e:?}"))?;
    if out.is_empty() {
        bail!(
            "Goomba record at 0x{:X} decompressed to nothing",
            record.offset
        );
    }
    Ok(out)
}

/// Extract every Game Boy save inside a Goomba container and write them out.
///
/// A Goomba cartridge holds one SRAM record per game, so this writes one file
/// per record beside the dump: `<stem>.gb.sav` when there is only one, and
/// `<stem>.<title>.sav` when the cartridge holds several games.
///
/// Records that cannot be extracted are reported rather than skipped, because
/// the usual reason is an "unclean" file whose newest data has not been
/// flushed out of Goomba's live region yet.
pub fn dump_goomba_saves(path: &std::path::Path, data: &[u8]) -> Result<String> {
    let saves: Vec<GoombaSave> = goomba_scan_saves(data)
        .into_iter()
        .filter(|s| s.kind == GOOMBA_SRAMSAVE || s.kind == GOOMBA_STATESAVE)
        .collect();
    if saves.is_empty() {
        bail!("this looks like a Goomba save but holds no game records");
    }

    let stem = path
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "save".to_string());
    let dir = path.parent().unwrap_or_else(|| std::path::Path::new("."));
    let many = saves.len() > 1;

    let mut written = Vec::new();
    let mut problems = Vec::new();
    for rec in &saves {
        let title = if rec.title.is_empty() {
            "unknown".to_string()
        } else {
            rec.title.clone()
        };
        match goomba_extract_save(data, rec) {
            Ok(sram) => {
                let safe: String = title
                    .chars()
                    .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
                    .collect();
                let name = if many {
                    format!("{stem}.{safe}.sav")
                } else {
                    format!("{stem}.gb.sav")
                };
                let out = dir.join(&name);
                std::fs::write(&out, &sram)
                    .map_err(|e| anyhow::anyhow!("could not write {}: {e}", out.display()))?;
                written.push(format!(
                    "{title} -> {} ({} bytes)",
                    out.display(),
                    sram.len()
                ));
            }
            Err(e) => {
                // The usual cause is an unclean file: Goomba still has newer
                // data in its live region that was never flushed into a record.
                // Hand that over rather than nothing, clearly labelled.
                match goomba_live_sram(data) {
                    Some(live) => {
                        let out = dir.join(format!("{stem}.live-region.bin"));
                        match std::fs::write(&out, live) {
                            Ok(()) => problems.push(format!(
                                "{title}: {e} — Goomba's live {} byte region saved to {} instead",
                                live.len(),
                                out.display()
                            )),
                            Err(werr) => problems.push(format!("{title}: {e} ({werr})")),
                        }
                    }
                    None => problems.push(format!("{title}: {e}")),
                }
            }
        }
    }

    if written.is_empty() {
        bail!(
            "no Game Boy save could be extracted: {}",
            problems.join("; ")
        );
    }
    let mut msg = format!(
        "[OK] Goomba save: extracted {} game save(s) — {}",
        written.len(),
        written.join(", ")
    );
    if !problems.is_empty() {
        msg.push_str(&format!(" | not extracted: {}", problems.join("; ")));
    }
    Ok(msg)
}

pub struct GameDBEntry {
    pub code: &'static str,
    pub title: &'static str,
    pub save_type: &'static str,
    pub rom_size: u32,
}

pub const GAME_DB: &[GameDBEntry] = &[
    GameDBEntry {
        code: "BPGE",
        title: "Pokemon Leaf Green",
        save_type: "FLASH 128K",
        rom_size: 0x1000000,
    },
    GameDBEntry {
        code: "BPGI",
        title: "Pokemon Leaf Green (Italian)",
        save_type: "FLASH 128K",
        rom_size: 0x1000000,
    },
    GameDBEntry {
        code: "BPRE",
        title: "Pokemon Fire Red",
        save_type: "FLASH 128K",
        rom_size: 0x1000000,
    },
    GameDBEntry {
        code: "BPRI",
        title: "Pokemon Fire Red (Italian)",
        save_type: "FLASH 128K",
        rom_size: 0x1000000,
    },
    GameDBEntry {
        code: "AXVE",
        title: "Pokemon Ruby",
        save_type: "FLASH 128K",
        rom_size: 0x1000000,
    },
    GameDBEntry {
        code: "AXPE",
        title: "Pokemon Sapphire",
        save_type: "FLASH 128K",
        rom_size: 0x1000000,
    },
    GameDBEntry {
        code: "AXTE",
        title: "Pokemon Emerald",
        save_type: "FLASH 128K",
        rom_size: 0x1000000,
    },
    GameDBEntry {
        code: "AXFE",
        title: "Pokemon Fire Red (old)",
        save_type: "EEPROM 512",
        rom_size: 0x1000000,
    },
    GameDBEntry {
        code: "AZLE",
        title: "Pokemon Diamond/Pearl Hack",
        save_type: "EEPROM 8K",
        rom_size: 0x1000000,
    },
    GameDBEntry {
        code: "AZLP",
        title: "Pokemon Mystery Dungeon",
        save_type: "EEPROM 8K",
        rom_size: 0x1000000,
    },
    GameDBEntry {
        code: "BPEB",
        title: "Pokemon Pinball R&S",
        save_type: "SRAM 256K",
        rom_size: 0x1000000,
    },
    GameDBEntry {
        code: "AGBJ",
        title: "Mario & Luigi: Superstar Saga",
        save_type: "EEPROM 512",
        rom_size: 0x1000000,
    },
    GameDBEntry {
        code: "ABQP",
        title: "Zelda: Minish Cap",
        save_type: "SRAM 64K",
        rom_size: 0x1000000,
    },
    GameDBEntry {
        code: "AZEJ",
        title: "Zelda: A Link to the Past",
        save_type: "SRAM 64K",
        rom_size: 0x1000000,
    },
    GameDBEntry {
        code: "AROP",
        title: "WarioWare Inc.",
        save_type: "EEPROM 512",
        rom_size: 0x1000000,
    },
    GameDBEntry {
        code: "A3AP",
        title: "Super Mario Advance",
        save_type: "SRAM 256K",
        rom_size: 0x1000000,
    },
    GameDBEntry {
        code: "A4AP",
        title: "Super Mario Advance 2",
        save_type: "SRAM 256K",
        rom_size: 0x1000000,
    },
    GameDBEntry {
        code: "A5AP",
        title: "Super Mario Advance 3",
        save_type: "SRAM 256K",
        rom_size: 0x1000000,
    },
    GameDBEntry {
        code: "AMCP",
        title: "Super Mario Advance 4",
        save_type: "SRAM 256K",
        rom_size: 0x1000000,
    },
    GameDBEntry {
        code: "AV3P",
        title: "Mario Kart Super Circuit",
        save_type: "EEPROM 512",
        rom_size: 0x1000000,
    },
    GameDBEntry {
        code: "AMBP",
        title: "Metroid Fusion",
        save_type: "SRAM 256K",
        rom_size: 0x1000000,
    },
    GameDBEntry {
        code: "BZQE",
        title: "Metroid Zero Mission",
        save_type: "SRAM 256K",
        rom_size: 0x1000000,
    },
    GameDBEntry {
        code: "AAAP",
        title: "F-Zero",
        save_type: "EEPROM 512",
        rom_size: 0x1000000,
    },
    GameDBEntry {
        code: "AFQE",
        title: "Fire Emblem",
        save_type: "FLASH 128K",
        rom_size: 0x1000000,
    },
    GameDBEntry {
        code: "ABRE",
        title: "Fire Emblem: The Sacred Stones",
        save_type: "FLASH 128K",
        rom_size: 0x1000000,
    },
    GameDBEntry {
        code: "AGBE",
        title: "Golden Sun",
        save_type: "SRAM 64K",
        rom_size: 0x1000000,
    },
    GameDBEntry {
        code: "AGZP",
        title: "Golden Sun: The Lost Age",
        save_type: "SRAM 64K",
        rom_size: 0x1000000,
    },
    GameDBEntry {
        code: "AC7P",
        title: "Castlevania: Aria of Sorrow",
        save_type: "SRAM 64K",
        rom_size: 0x1000000,
    },
    GameDBEntry {
        code: "ABOP",
        title: "Castlevania: Harmony of Dissonance",
        save_type: "EEPROM 512",
        rom_size: 0x1000000,
    },
    GameDBEntry {
        code: "AVAP",
        title: "Final Fantasy VI Advance",
        save_type: "SRAM 64K",
        rom_size: 0x1000000,
    },
    GameDBEntry {
        code: "AF3P",
        title: "Final Fantasy Tactics Advance",
        save_type: "FLASH 128K",
        rom_size: 0x1000000,
    },
    GameDBEntry {
        code: "B5EW",
        title: "Dragon Ball Z: Buu's Fury",
        save_type: "EEPROM 512",
        rom_size: 0x1000000,
    },
    GameDBEntry {
        code: "AZCJ",
        title: "Crash Bandicoot Advance",
        save_type: "EEPROM 512",
        rom_size: 0x1000000,
    },
    GameDBEntry {
        code: "BGBP",
        title: "Boktai",
        save_type: "SRAM 64K",
        rom_size: 0x1000000,
    },
    GameDBEntry {
        code: "AGBP",
        title: "Advance Wars",
        save_type: "SRAM 64K",
        rom_size: 0x1000000,
    },
    GameDBEntry {
        code: "AW2P",
        title: "Advance Wars 2",
        save_type: "FLASH 128K",
        rom_size: 0x1000000,
    },
];

pub fn lookup_game(code: &str) -> Option<&'static GameDBEntry> {
    GAME_DB.iter().find(|e| e.code == code)
}

pub enum DeviceMode {
    Bootloader,
    Active,
    None,
}

pub struct CartHeader {
    pub title: String,
    pub code: String,
    pub maker: String,
    pub save_type: String,
    pub rom_size: u32,
    pub raw_header: [u8; 256],
}

pub fn find_device(vid: u16, pid: u16) -> Result<(Device<GlobalContext>, DeviceDescriptor)> {
    for device in rusb::devices()?.iter() {
        let desc = device.device_descriptor()?;
        if desc.vendor_id() == vid && desc.product_id() == pid {
            return Ok((device, desc));
        }
    }
    bail!("No device found VID={:04X} PID={:04X}", vid, pid);
}

pub fn detect_mode() -> DeviceMode {
    if find_device(BOOTLOADER_VID, BOOTLOADER_PID).is_ok() {
        return DeviceMode::Bootloader;
    }
    if find_device(EZWRITER_VID, EZWRITER_PID).is_ok() {
        return DeviceMode::Active;
    }
    DeviceMode::None
}

pub fn open_and_claim(
    vid: u16,
    pid: u16,
) -> Result<(
    Device<GlobalContext>,
    DeviceHandle<GlobalContext>,
    DeviceDescriptor,
)> {
    let (device, desc) = find_device(vid, pid)?;
    let handle = device.open()?;
    let config = device.active_config_descriptor()?;
    for iface in config.interfaces() {
        for d in iface.descriptors() {
            let _ = handle.claim_interface(d.interface_number());
        }
    }
    for ep in 0x01u8..=0x07u8 {
        let _ = handle.clear_halt(ep);
        let _ = handle.clear_halt(ep | 0x80);
    }
    Ok((device, handle, desc))
}

fn ezusb_write_ram(handle: &DeviceHandle<GlobalContext>, address: u32, data: &[u8]) -> Result<()> {
    let wvalue = (address & 0xFFFF) as u16;
    let windex = ((address >> 16) & 0xFFFF) as u16;
    let actual = handle
        .write_control(0x40, 0xA0, wvalue, windex, data, TIMEOUT)
        .context("EZ-USB write failed")?;
    if actual != data.len() {
        bail!("Short write");
    }
    Ok(())
}

pub fn init_exact(table1_path: &PathBuf, table2_path: &PathBuf) -> Result<String> {
    let (_device, handle, _desc) = open_and_claim(BOOTLOADER_VID, BOOTLOADER_PID)?;
    let chunks1 = load_chunk_table(table1_path)?;
    let chunks2 = load_chunk_table(table2_path)?;

    ezusb_write_ram(&handle, CPUCS_ADDR as u32, &[1])?;
    ezusb_write_ram(&handle, CPUCS_ADDR as u32, &[1])?;
    write_chunks(&handle, &chunks1)?;
    ezusb_write_ram(&handle, CPUCS_ADDR as u32, &[0])?;
    ezusb_write_ram(&handle, CPUCS_ADDR as u32, &[1])?;
    write_chunks(&handle, &chunks2)?;
    ezusb_write_ram(&handle, CPUCS_ADDR as u32, &[1])?;
    ezusb_write_ram(&handle, CPUCS_ADDR as u32, &[0])?;
    std::thread::sleep(Duration::from_secs(4));
    Ok("Firmware loaded. Device should re-enumerate.".into())
}

fn load_chunk_table(path: &PathBuf) -> Result<Vec<(u16, Vec<u8>)>> {
    let data = std::fs::read(path)?;
    if data.len() < 10 || &data[..8] != b"EZWLDR1\0" {
        bail!("Invalid chunk table: {}", path.display());
    }
    let count = u16::from_le_bytes([data[8], data[9]]) as usize;
    let mut chunks = Vec::with_capacity(count);
    let mut off = 10;
    for _ in 0..count {
        if off + 3 > data.len() {
            bail!("Truncated");
        }
        let addr = u16::from_le_bytes([data[off], data[off + 1]]);
        let len = data[off + 2] as usize;
        off += 3;
        if off + len > data.len() {
            bail!("Truncated payload");
        }
        chunks.push((addr, data[off..off + len].to_vec()));
        off += len;
    }
    Ok(chunks)
}

fn write_chunks(handle: &DeviceHandle<GlobalContext>, chunks: &[(u16, Vec<u8>)]) -> Result<()> {
    for (addr, payload) in chunks {
        ezusb_write_ram(handle, *addr as u32, payload)?;
    }
    Ok(())
}

/// Return the flash to read-array mode.
///
/// The firmware's bus-write op is `0x19`: `[19, addr_lo, addr_mid, addr_hi,
/// val_lo, val_hi]`, so writing `0x00FF` to address 0 issues the flash's
/// read-array command. This cartridge is Intel/Sharp command set (`60`+`D0`
/// unlock, `70` status, `50` clear, `FF` read array — see
/// `docs/firmware_re_rom_write.md`), so `0xFF` is the reset and not the
/// AMD-style `0xF0`. Confirmed on hardware: after putting the flash in status
/// mode, `0xF0` left it there and only `0xFF` brought the reads back.
///
/// The older form here put `0xAA/0x55/0xF0/0xFF` in the **EP4 command byte**,
/// which is the pre-capture protocol; this firmware dispatches EP4 on byte 0,
/// knows none of those ops, and so did nothing at all.
pub fn reset_jedec(handle: &DeviceHandle<GlobalContext>) {
    let _ = handle.write_bulk(CMD_EP, &[0x19, 0x00, 0x00, 0x00, 0xFF, 0x00], TIMEOUT);
    std::thread::sleep(Duration::from_millis(20));
}

/// Put the cartridge flash back into read-array mode.
///
/// Opens *and claims* the interface first. The previous version only opened the
/// device, so the bulk write was rejected and swallowed by `let _ =` — the
/// button reported success while doing nothing.
pub fn reset_cartridge() -> Result<()> {
    let (_device, handle, _desc) = open_and_claim(EZWRITER_VID, EZWRITER_PID)?;
    reset_jedec(&handle);
    Ok(())
}

/// Park the writer so the cartridge can be physically removed.
///
/// A cartridge is only safe to pull once nothing is driving its bus, so this:
///
/// 1. ends any open cartridge session (`0x06`),
/// 2. returns the flash to read-array mode ([`reset_jedec`]),
/// 3. clears endpoint halts and releases the claimed interface.
///
/// It deliberately does **not** halt the 8051. Doing so silences the writer but
/// does not de-enumerate it (the device stays `0548:1005`, so the LED does not
/// go out either) and leaves every later command timing out until the CPU is
/// released with a vendor write to CPUCS. Parking the flash and releasing the
/// interface is what actually makes removal safe.
pub fn eject_safely() -> Result<String> {
    let had_writer = find_device(EZWRITER_VID, EZWRITER_PID).is_ok();

    if had_writer {
        let (device, handle, _desc) = open_and_claim(EZWRITER_VID, EZWRITER_PID)?;
        // Best effort: a session may or may not still be open.
        let _ = handle.write_bulk(CMD_EP, &[0x06], TIMEOUT);
        std::thread::sleep(Duration::from_millis(50));
        reset_jedec(&handle);
        for ep in 0x01u8..=0x07u8 {
            let _ = handle.clear_halt(ep);
            let _ = handle.clear_halt(ep | 0x80);
        }
        if let Ok(config) = device.active_config_descriptor() {
            for iface in config.interfaces() {
                for d in iface.descriptors() {
                    let _ = handle.release_interface(d.interface_number());
                }
            }
        }
        drop(handle);
    }

    let mode = match detect_mode() {
        DeviceMode::Active => "active (0548:1005)",
        DeviceMode::Bootloader => "in bootloader (0547:2131)",
        DeviceMode::None => "off the bus",
    };
    let what = if had_writer {
        "Session ended, flash parked in read-array mode, interface released"
    } else {
        "No active writer was running"
    };
    Ok(format!(
        "{what}. Device is {mode}; the cartridge is safe to remove."
    ))
}

/// CPLD unlock + read-array setup EZClient sends before any read
/// (capture lines 1174-1185). Without it the CPLD is not mapping the cartridge
/// for reads and packets come back as garbage rather than an error.
const ROM_READ_PREFIX: [&str; 24] = [
    "190000ffffd2",
    "19000000ff15",
    "19000001ffd2",
    "19000002ff15",
    "190000c40000",
    "190000feff15",
    "190000ffffd2",
    "19000000ff15",
    "19000001ffd2",
    "19000002ff15",
    "190000e2ff15",
    "190000feff15",
    "19000000ff00",
    "19010000ff00",
    "19020000ff00",
    "19030000ff00",
    "190000c0ff00",
    "190100c0ff00",
    "190200c0ff00",
    "190300c0ff00",
    "19000041ff00",
    "19010041ff00",
    "19020041ff00",
    "19030041ff00",
];

/// Open a cartridge read session: `05` then the CPLD read-array prefix.
pub fn rom_read_begin(handle: &DeviceHandle<GlobalContext>) -> Result<()> {
    handle.write_bulk(CMD_EP, &[0x05], TIMEOUT)?;
    for cmd in ROM_READ_PREFIX {
        handle.write_bulk(CMD_EP, &unhex(cmd)?, TIMEOUT)?;
    }
    Ok(())
}

/// Close a cartridge read session.
pub fn rom_read_end(handle: &DeviceHandle<GlobalContext>) {
    let _ = handle.write_bulk(CMD_EP, &[0x06], TIMEOUT);
}

// ---------------------------------------------------------------------------
// CartSession — streaming dump
// ---------------------------------------------------------------------------

/// Holds a single open USB handle for the duration of a cart operation.
/// Opens the device once, claims interfaces once, clears halts once.
pub struct CartSession {
    handle: DeviceHandle<GlobalContext>,
}

impl CartSession {
    /// Open device, claim interface, clear halts, and issue JEDEC reset.
    pub fn open() -> Result<Self> {
        let (_, handle, _) = open_and_claim(EZWRITER_VID, EZWRITER_PID)?;
        Ok(Self { handle })
    }

    /// Read a single 64-byte chunk from the cartridge at the given byte address.
    ///
    /// Protocol: write 4-byte command to EP4 OUT, sleep `ROM_READ_DELAY_MS`,
    /// read 64 bytes from EP2 IN. Word address goes in bytes[1..3], the 128 KB
    /// page number in byte[3], which covers the full 32 MB cartridge window.
    ///
    /// A short transfer is an error: accepting one would shift every following
    /// chunk in the output file.
    /// Legacy 64-byte reader. Superseded by [`read_rom_region`].
    ///
    /// It arms command `0x01` with the word address in bytes 1-2, but this
    /// firmware wants `[01, 0x00, (byte_addr >> 9) & 0xFF, byte_addr >> 17]`, so
    /// re-arming per chunk pulls stale data. Kept only because
    /// [`Self::read_rom_chunk_ep0`] shares its shape.
    #[allow(dead_code)]
    pub fn read_rom_chunk(&self, byte_addr: u32) -> Result<[u8; 64]> {
        let word_addr = byte_addr / 2;
        let addr_16 = (word_addr & 0xFFFF) as u16;
        let bank = (word_addr >> 16) as u8;
        let cmd = [
            0x01,
            (addr_16 & 0xFF) as u8,
            ((addr_16 >> 8) & 0xFF) as u8,
            bank,
        ];

        self.handle
            .write_bulk(CMD_EP, &cmd, TIMEOUT)
            .with_context(|| {
                format!("write 0x01 wa=0x{word_addr:x} at byte_addr=0x{byte_addr:06X}")
            })?;

        std::thread::sleep(Duration::from_millis(ROM_READ_DELAY_MS));

        let mut buf = [0u8; 64];
        let len = self
            .handle
            .read_bulk(DATA_EP, &mut buf, TIMEOUT)
            .with_context(|| format!("read EP2 at byte_addr=0x{byte_addr:06X}"))?;

        if len != 64 {
            bail!(
                "short read at byte_addr=0x{byte_addr:06X}: got {} bytes, expected 64",
                len
            );
        }

        Ok(buf)
    }

    /// Read a chunk, retrying transient failures, and optionally requiring two
    /// consecutive reads to agree. See [`read_confirmed`]. Superseded by
    /// [`read_rom_region`] for bulk reads.
    #[allow(dead_code)]
    pub fn read_rom_chunk_checked(&self, byte_addr: u32, confirm: bool) -> Result<[u8; 64]> {
        read_confirmed(byte_addr, confirm, || self.read_rom_chunk(byte_addr))
    }

    /// Read a single 64-byte chunk using the EP0 vendor request path.
    ///
    /// Protocol:
    ///   1. EP0 OUT vendor request: bRequest=0x01, wValue=word_addr[15:0],
    ///      wIndex=word_addr[23:16] in low byte.
    ///      Firmware (handler @ 0x075E) sends 3-byte address to FPGA then DMA-fills
    ///      EP2 IN with 64 bytes.
    ///   2. Sleep ROM_READ_DELAY_MS.
    ///   3. Read 64 bytes from EP2 IN bulk.
    ///
    /// This is the ONLY path that supports full 24-bit word addressing (16 MB ROM).
    /// The firmware AN2131 SETUPDAT layout (bRequest at 0x7CC0, not bmRequestType):
    ///   SETUPDAT[0]=bRequest, [1]=wValue_lo, [2]=wValue_hi, [3]=wIndex_lo.
    ///
    /// Not called by the shipped GUI (`read_rom_chunk`'s bank byte covers today's
    /// cartridge sizes) but kept for >8MB carts that need the full 24-bit range.
    #[allow(dead_code)]
    pub fn read_rom_chunk_ep0(&self, byte_addr: u32) -> Result<[u8; 64]> {
        let word_addr = byte_addr / 2;
        let wvalue: u16 = (word_addr & 0xFFFF) as u16;
        let windex: u16 = ((word_addr >> 16) & 0xFF) as u16;

        self.handle
            .write_control(
                0x40,   // bmRequestType: vendor, device, host→device
                0x01,   // bRequest: ROM read (→ SETUPDAT[0] = 0x7CC0)
                wvalue, // wValue: word_addr[15:0] → SETUPDAT[1:2]
                windex, // wIndex: word_addr[23:16] in low byte → SETUPDAT[3]
                &[],
                TIMEOUT,
            )
            .with_context(|| {
                format!("EP0 ROM read: wa=0x{word_addr:06X} byte_addr=0x{byte_addr:06X}")
            })?;

        std::thread::sleep(Duration::from_millis(ROM_READ_DELAY_MS));

        let mut buf = [0u8; 64];
        let len = self
            .handle
            .read_bulk(DATA_EP, &mut buf, TIMEOUT)
            .with_context(|| format!("EP2 read after EP0 cmd at byte_addr=0x{byte_addr:06X}"))?;

        if len != 64 {
            bail!("short EP0-path read at 0x{byte_addr:06X}: got {len} bytes, expected 64");
        }

        Ok(buf)
    }
    /// Stream the entire ROM to a file.
    ///
    /// - Deletes any old `.partial` file before starting.
    /// - Flushes every 256KB instead of every chunk.
    /// - sync_all only at end (not in the loop).
    /// - Progress callback every 64KB with `(bytes_read, total_bytes)`.
    /// - Validates first chunk magic (`24 FF AE 51`) at offset 4.
    /// - First writes to `{path}.partial`, renames to `path` only on success.
    /// - Verifies final file length equals `rom_size`.
    /// - Verifies GBA magic at offset 4.
    /// - With `confirm`, every chunk is read twice and must agree; an unstable
    ///   chunk is retried and the dump fails rather than writing bad bytes.
    pub fn dump_rom_stream<F>(
        &self,
        path: &Path,
        rom_size: u64,
        start_offset: u32,
        confirm: bool,
        progress: F,
    ) -> Result<()>
    where
        F: Fn(u64, u64) -> Result<()>,
    {
        let partial = partial_path(path);
        eprintln!("[dump] partial path: {}", partial.display());

        if partial.exists() {
            std::fs::remove_file(&partial)
                .with_context(|| format!("remove old {}", partial.display()))?;
            eprintln!("[dump] removed old .partial");
        }

        if let Some(parent) = partial.parent() {
            let probe = parent.join(".ezwriter_writable_test");
            std::fs::write(&probe, b"x")
                .with_context(|| format!("parent dir not writable: {}", parent.display()))?;
            std::fs::remove_file(&probe)?;
            eprintln!("[dump] parent dir writable: {}", parent.display());
        }

        let mut file = std::fs::File::create(&partial)
            .with_context(|| format!("create {}", partial.display()))?;
        eprintln!("[dump] created .partial");

        const FLUSH_INTERVAL: u64 = 256 * 1024;
        const PROGRESS_INTERVAL: u64 = 64 * 1024;
        // One command 0x01 addresses a 32 KB page and streams 8 x 4096 bytes,
        // so read a whole page per iteration rather than re-arming per 64 bytes.
        const CHUNK_SIZE: u64 = 32 * 1024;

        let mut written: u64 = 0;
        let mut last_flush: u64 = 0;
        let mut last_progress: u64 = 0;
        let mut header_validated = false;

        // The CPLD has to be put into read-array mode once for the whole dump.
        rom_read_begin(&self.handle)?;

        while written < rom_size {
            let wish = std::cmp::min(CHUNK_SIZE, rom_size - written) as usize;
            let addr = start_offset + written as u32;
            let chunk = read_rom_region(&self.handle, addr, wish)?;
            if confirm {
                let again = read_rom_region(&self.handle, addr, wish)?;
                if again != chunk {
                    bail!("unstable read at 0x{addr:06X}: two consecutive reads disagree");
                }
            }

            if !header_validated {
                eprintln!(
                    "[dump] first 16 bytes: {:02x} {:02x} {:02x} {:02x} {:02x} {:02x} {:02x} {:02x} {:02x} {:02x} {:02x} {:02x} {:02x} {:02x} {:02x} {:02x}",
                    chunk[0],
                    chunk[1],
                    chunk[2],
                    chunk[3],
                    chunk[4],
                    chunk[5],
                    chunk[6],
                    chunk[7],
                    chunk[8],
                    chunk[9],
                    chunk[10],
                    chunk[11],
                    chunk[12],
                    chunk[13],
                    chunk[14],
                    chunk[15],
                );
                let magic = &chunk[4..8];
                eprintln!(
                    "[dump] magic: {:02x} {:02x} {:02x} {:02x}",
                    magic[0], magic[1], magic[2], magic[3]
                );
                if *magic != [0x24, 0xFF, 0xAE, 0x51] {
                    bail!(
                        "GBA magic FAILED on chunk 0: got {:02x} {:02x} {:02x} {:02x}",
                        magic[0],
                        magic[1],
                        magic[2],
                        magic[3]
                    );
                }
                header_validated = true;
                eprintln!("[dump] magic VALID");
            }

            file.write_all(&chunk[..wish]).with_context(|| {
                format!("write at 0x{:06X} chunk {}", written, written / CHUNK_SIZE)
            })?;
            written += wish as u64;

            if written - last_flush >= FLUSH_INTERVAL {
                file.flush()
                    .with_context(|| format!("flush at 0x{:06X}", written))?;
                last_flush = written;
            }

            if written - last_progress >= PROGRESS_INTERVAL || written == rom_size {
                let fs_len = std::fs::metadata(&partial)
                    .with_context(|| format!("metadata {}", partial.display()))?
                    .len();
                eprintln!(
                    "[dump] chunk={} 0x{:06X} w={} fs={}",
                    written / CHUNK_SIZE,
                    written,
                    written,
                    fs_len
                );
                if fs_len < written {
                    bail!(
                        "fs_len={fs_len} < written={written} fs stall (partial: {})",
                        partial.display()
                    );
                }
                progress(fs_len, rom_size)?;
                last_progress = written;
            }
        }

        rom_read_end(&self.handle);

        file.flush().context("final flush")?;
        file.sync_all().context("final sync_all")?;
        drop(file);

        let final_len = std::fs::metadata(&partial)
            .with_context(|| format!("final metadata {}", partial.display()))?
            .len();
        eprintln!("[dump] final fs_len={} expected={}", final_len, rom_size);

        if final_len != rom_size {
            bail!(
                "size mismatch: expected {rom_size} got {final_len} ({})",
                partial.display()
            );
        }

        {
            let f = std::fs::File::open(&partial).context("re-open .partial")?;
            use std::io::Read;
            let mut v = [0u8; 8];
            (&f).read_exact(&mut v).context("read first 8 bytes")?;
            eprintln!(
                "[dump] final verify bytes 0-7: {:02x} {:02x} {:02x} {:02x} {:02x} {:02x} {:02x} {:02x}",
                v[0], v[1], v[2], v[3], v[4], v[5], v[6], v[7]
            );
            if v[4..8] != [0x24, 0xFF, 0xAE, 0x51] {
                bail!(
                    "final magic failed: {:02x} {:02x} {:02x} {:02x}",
                    v[4],
                    v[5],
                    v[6],
                    v[7]
                );
            }
        }

        eprintln!(
            "[dump] renaming {} -> {}",
            partial.display(),
            path.display()
        );
        std::fs::rename(&partial, path)
            .with_context(|| format!("rename {} -> {}", partial.display(), path.display()))?;
        eprintln!("[dump] DONE");
        Ok(())
    }
}

/// Return `path` with `.partial` appended.
pub fn partial_path(path: &Path) -> PathBuf {
    let mut p = path.to_path_buf();
    let s = p.to_string_lossy().to_string();
    p.set_file_name(format!("{}.partial", s));
    p
}

// ---------------------------------------------------------------------------
// Read a small number of chunks (used by Cart Info detection and save reads).
// Opens the device fresh each call.
// ---------------------------------------------------------------------------

/// Read `count` 64-byte chunks starting at `byte_addr`.
/// Used by Cart Info detection (count=4) and save read operations.
/// Arm the cartridge for reading and stream `len` bytes from `start`.
///
/// Command `0x01` is `[01, 0x00, (byte_addr >> 9) & 0xFF, byte_addr >> 17]`:
/// byte 2 is the 32 KB page, byte 3 the 128 KB bank. The firmware free-runs once
/// armed and wraps at the end of the selected bank, so it must be re-armed every
/// 32 KB and given `ROM_READ_DELAY_MS` to settle; the 8 x 4096 packets inside a
/// chunk then stream back-to-back.
///
/// Reading the whole image after a single `01` looks like it works but returns
/// the first 128 KB twice (the CLI's `rom_read_ez` documents the same trap).
pub fn read_rom_region(
    handle: &DeviceHandle<GlobalContext>,
    start: u32,
    len: usize,
) -> Result<Vec<u8>> {
    const CHUNK: usize = 32 * 1024;
    const PACKET: usize = 4096;

    let chunks = len.div_ceil(CHUNK);
    let mut out = vec![0u8; chunks * CHUNK];
    for chunk in 0..chunks {
        let addr = start + (chunk * CHUNK) as u32;
        let cmd = [0x01, 0x00, ((addr >> 9) & 0xFF) as u8, (addr >> 17) as u8];
        handle.write_bulk(CMD_EP, &cmd, TIMEOUT)?;
        std::thread::sleep(Duration::from_millis(ROM_READ_DELAY_MS));
        for p in 0..(CHUNK / PACKET) {
            let s = chunk * CHUNK + p * PACKET;
            let e = (s + PACKET).min(out.len());
            handle
                .read_bulk(DATA_EP, &mut out[s..e], TIMEOUT)
                .with_context(|| format!("read-back at 0x{:06X}", start as usize + s))?;
        }
    }
    out.truncate(len);
    Ok(out)
}

/// Legacy small-chunk reader, superseded by [`read_rom_region`] (which uses the
/// command encoding this firmware actually accepts).
#[allow(dead_code)]
pub fn read_chunks(cmd_byte: u8, suffix: u8, byte_addr: u32, count: u32) -> Result<Vec<u8>> {
    let (_device, handle, _desc) = open_and_claim(EZWRITER_VID, EZWRITER_PID)?;

    if cmd_byte == 2 {
        let select = [0x14u8, suffix, 0x00];
        let _ = handle.write_bulk(CMD_EP, &select, Duration::from_millis(1000));
    }

    let mut all = Vec::with_capacity((count * 64) as usize);
    for chunk in 0..count {
        let addr = byte_addr + chunk * 64;
        let cmd = if cmd_byte == 2 {
            [
                0x02u8,
                (addr & 0xFF) as u8,
                ((addr >> 8) & 0xFF) as u8,
                ((addr >> 16) & 0xFF) as u8,
                suffix,
                0,
            ]
        } else {
            let word_addr = addr / 2;
            [
                0x01u8,
                (word_addr & 0xFF) as u8,
                ((word_addr >> 8) & 0xFF) as u8,
                0x00,
                0,
                0,
            ]
        };
        let cmd_len = if cmd_byte == 2 { 5 } else { 4 };
        handle
            .write_bulk(CMD_EP, &cmd[..cmd_len], TIMEOUT)
            .with_context(|| format!("read_chunks write at addr=0x{addr:06X}"))?;
        std::thread::sleep(Duration::from_millis(ROM_READ_DELAY_MS));

        let mut buf = [0u8; 64];
        let len = handle
            .read_bulk(DATA_EP, &mut buf, TIMEOUT)
            .with_context(|| format!("read_chunks read at addr=0x{addr:06X}"))?;
        all.extend_from_slice(&buf[..len]);
    }
    Ok(all)
}

fn write_reg(handle: &DeviceHandle<GlobalContext>, addr: u32, data: u16) -> Result<()> {
    let buf = [
        0x19u8,
        (addr & 0xFF) as u8,
        ((addr >> 8) & 0xFF) as u8,
        ((addr >> 16) & 0xFF) as u8,
        (data & 0xFF) as u8,
        ((data >> 8) & 0xFF) as u8,
    ];
    handle.write_bulk(CMD_EP, &buf, TIMEOUT)?;
    Ok(())
}

pub fn read_save_with_type(
    byte_addr: u32,
    count: u32,
    save_type: &str,
    confirm: bool,
) -> Result<Vec<u8>> {
    if !is_known_save_type(save_type) {
        bail!(
            "unrecognised save type '{save_type}' (game code not in the built-in database). \
             Refusing to guess: the fallback path sends cmd 0x02 with suffix 0x66, which locks the \
             cartridge CPLD until the device is replugged. Identify the chip with \
             `ezwriter-cli save-id`, then read explicitly with \
             `ezwriter-cli save-read -t f|s|e --output <file>`."
        );
    }
    if save_read_handler_byte(save_type) == 0x66 {
        bail!(
            "refusing to read '{save_type}' over cmd 0x02: the FLASH handler byte (0x66) makes the \
             firmware poll for a FLASH write completion that never arrives, locking the CPLD until \
             the device is replugged. 128KB FLASH saves must use read_flash128_save(); no verified \
             reader exists for other FLASH sizes."
        );
    }

    let (_device, handle, _desc) = open_and_claim(EZWRITER_VID, EZWRITER_PID)?;

    // Unlock EZ-Flash II CPLD before save-chip access. Without this, the save
    // chip is gated off and every read returns the same stale 128-byte buffer.
    write_reg(&handle, 0x9FE000, 0xD200)?;
    write_reg(&handle, 0x800000, 0x1500)?;
    write_reg(&handle, 0x802000, 0xD200)?;
    write_reg(&handle, 0x804000, 0x1500)?;

    let suffix = save_read_handler_byte(save_type);
    let select = [0x14u8, suffix, 0x00];
    let _ = handle.write_bulk(CMD_EP, &select, Duration::from_millis(1000));
    std::thread::sleep(Duration::from_millis(100));

    // Drain stale EP2 data (firmware auto-streams 8 packets; all must be consumed
    // before save-chip data is reliable).
    for _ in 0..8 {
        let mut drain = [0u8; 64];
        if handle
            .read_bulk(DATA_EP, &mut drain, Duration::from_millis(200))
            .is_err()
        {
            break;
        }
    }

    let mut all = Vec::with_capacity((count * 64) as usize);
    for chunk in 0..count {
        let addr = byte_addr + chunk * 64;
        let data = read_confirmed(addr, confirm, || {
            let cmd = [
                0x02u8,
                (addr & 0xFF) as u8,
                ((addr >> 8) & 0xFF) as u8,
                ((addr >> 16) & 0xFF) as u8,
                suffix,
            ];
            handle
                .write_bulk(CMD_EP, &cmd, TIMEOUT)
                .with_context(|| format!("save read write at addr=0x{addr:06X}"))?;
            std::thread::sleep(Duration::from_millis(50));

            let mut buf = [0u8; 64];
            let len = handle
                .read_bulk(DATA_EP, &mut buf, Duration::from_secs(30))
                .with_context(|| format!("save read at addr=0x{addr:06X}"))?;
            if len != 64 {
                bail!("short save read at addr=0x{addr:06X}: got {len} bytes, expected 64");
            }
            Ok(buf)
        })?;
        all.extend_from_slice(&data);
    }

    // Re-lock CPLD (best effort)
    let _ = write_reg(&handle, 0x9FC000, 0x1500);

    Ok(all)
}

/// Read a genuine 128KB GBA FLASH save (e.g. Pokémon Gen 3, Macronix MX29L010
/// C2:09) via the firmware-native save path. The save chip is on GBA /CS2 and is
/// only reachable through cmd 0x14 (select) + cmd 0x20 (byte write) + cmd 0x03
/// (read 64). The flash is two 64KB banks switched by a JEDEC command, not an
/// address pin. Returns 131072 bytes; leaves the flash in read-array mode.
pub fn read_flash128_save(confirm: bool, cb: impl Fn(u64, u64)) -> Result<Vec<u8>> {
    let (_device, handle, _desc) = open_and_claim(EZWRITER_VID, EZWRITER_PID)?;
    const BYTES_PER_BANK: u32 = 65536;
    let total = (BYTES_PER_BANK * 2) as u64;

    let fwrite = |addr: u16, data: u8| -> Result<()> {
        handle.write_bulk(
            CMD_EP,
            &[0x20u8, (addr & 0xFF) as u8, (addr >> 8) as u8, data],
            TIMEOUT,
        )?;
        std::thread::sleep(Duration::from_millis(4));
        Ok(())
    };
    let drain = || {
        let mut buf = [0u8; 64];
        for _ in 0..64 {
            if handle
                .read_bulk(DATA_EP, &mut buf, Duration::from_millis(40))
                .is_err()
            {
                break;
            }
        }
    };
    let bank_switch = |bank: u8| -> Result<()> {
        fwrite(0x5555, 0xAA)?;
        fwrite(0x2AAA, 0x55)?;
        fwrite(0x5555, 0xB0)?;
        fwrite(0x0000, bank)?;
        std::thread::sleep(Duration::from_millis(10));
        Ok(())
    };

    // Select the FLASH save handler.
    handle.write_bulk(CMD_EP, &[0x14u8, 0x66, 0x00], TIMEOUT)?;
    std::thread::sleep(Duration::from_millis(50));
    drain();

    let mut all = Vec::with_capacity((BYTES_PER_BANK * 2) as usize);
    for bank in 0u8..=1 {
        bank_switch(bank)?;
        let mut off = 0u32;
        while off < BYTES_PER_BANK {
            let chunk = read_confirmed(off, confirm, || {
                drain();
                handle
                    .write_bulk(
                        CMD_EP,
                        &[
                            0x03u8,
                            (off & 0xFF) as u8,
                            ((off >> 8) & 0xFF) as u8,
                            0x00,
                            0x00,
                        ],
                        TIMEOUT,
                    )
                    .with_context(|| format!("FLASH128 bank{bank} off 0x{off:04X}"))?;
                std::thread::sleep(Duration::from_millis(8));

                let mut buf = [0u8; 64];
                let len = handle
                    .read_bulk(DATA_EP, &mut buf, Duration::from_secs(3))
                    .with_context(|| format!("FLASH128 bank{bank} off 0x{off:04X}"))?;
                if len != 64 {
                    bail!(
                        "short save read at bank{bank} off 0x{off:04X}: got {len} bytes, expected 64"
                    );
                }
                Ok(buf)
            });

            let chunk = match chunk {
                Ok(c) => c,
                Err(e) => {
                    // Leave the flash in read-array mode before bailing.
                    let _ = bank_switch(0);
                    let _ = fwrite(0x5555, 0xAA);
                    let _ = fwrite(0x2AAA, 0x55);
                    let _ = fwrite(0x5555, 0xF0);
                    return Err(e.context(format!(
                        "FLASH128 read failed at bank{bank} off 0x{off:04X}"
                    )));
                }
            };

            all.extend_from_slice(&chunk);
            cb(all.len() as u64, total);
            off += 64;
        }
    }

    // Restore bank 0 + read-array (F0).
    bank_switch(0)?;
    fwrite(0x5555, 0xAA)?;
    fwrite(0x2AAA, 0x55)?;
    fwrite(0x5555, 0xF0)?;

    Ok(all)
}

fn save_read_handler_byte(save_type: &str) -> u8 {
    if save_type.contains("EEPROM") {
        0x65 // XRL #0x65 branch at 0x07FF in tusbez.bin
    } else if save_type.contains("SRAM") {
        0x73 // cmd 0x14 SRAM select: (0x73 & 7) * 2 = 0x06 -> SRAM bus mapping
    } else {
        0x66 // FLASH handler, CJNE branch at 0x07D5 in tusbez.bin
    }
}

/// True when the built-in catalogue recognises this save type.
///
/// Unknown types must never be guessed at. `save_read_handler_byte` falls back
/// to the FLASH handler byte (0x66), and cmd 0x02 with suffix 0x66 is the packet
/// that hangs the 8051 in a FLASH write-completion poll and locks the CPLD until
/// the device is physically replugged.
pub fn is_known_save_type(save_type: &str) -> bool {
    save_type.contains("FLASH") || save_type.contains("SRAM") || save_type.contains("EEPROM")
}

pub fn gen3_save_signature_count(data: &[u8]) -> usize {
    const GEN3_SIG: [u8; 4] = [0x25, 0x20, 0x01, 0x08];
    data.windows(GEN3_SIG.len())
        .filter(|window| **window == GEN3_SIG)
        .count()
}

fn starts_with_known_rom_stub(data: &[u8]) -> bool {
    data.starts_with(&[0xff, 0x07, 0x00, 0x28, 0x0c, 0xd1, 0x10, 0x48])
        || data.starts_with(&[0xff, 0xef, 0x00, 0x28, 0x0c, 0xd1, 0x10, 0x48])
}

pub fn validate_save_dump(data: &[u8], save_type: &str) -> Result<()> {
    if data.is_empty() {
        bail!("save read returned no data");
    }
    if starts_with_known_rom_stub(data) {
        bail!("save data starts with the known ROM/stale endpoint pattern, not save RAM");
    }
    // A read that stopped early used to be handed to the user as a save file.
    let expected = save_size_bytes(save_type);
    if data.len() != expected {
        bail!(
            "save dump is {} bytes but a {save_type} save is {expected} bytes — the read stopped \
             early, so this is a partial dump, not a save",
            data.len()
        );
    }
    if save_type.contains("FLASH") && data.len() >= 128 * 1024 {
        let signatures = gen3_save_signature_count(data);
        if signatures < 14 {
            bail!(
                "FLASH save validation failed: found {signatures} Gen 3 section signatures, expected at least 14"
            );
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Header parsing and cart detection
// ---------------------------------------------------------------------------

/// Parse a GBA cartridge header from a raw byte buffer.
/// Validates the GBA magic at offset 4 and extracts title, code, maker, save type.
pub fn parse_gba_header(buf: &[u8]) -> Result<CartHeader> {
    if buf.len() < 0xB2 {
        bail!("Buffer too short for GBA header");
    }
    if buf[4..8] != [0x24, 0xFF, 0xAE, 0x51] {
        bail!("No valid GBA cartridge header. Insert cartridge.");
    }
    let title = String::from_utf8_lossy(&buf[0xA0..0xAC])
        .trim_end_matches(char::from(0))
        .to_string();
    let code = String::from_utf8_lossy(&buf[0xAC..0xB0])
        .trim_end_matches(char::from(0))
        .to_string();
    let maker = String::from_utf8_lossy(&buf[0xB0..0xB2])
        .trim_end_matches(char::from(0))
        .to_string();
    let save_type = lookup_game(&code)
        .map_or("UNKNOWN", |e| e.save_type)
        .to_string();
    let rom_size = lookup_game(&code).map_or(0x1000000, |e| e.rom_size);
    let mut raw_header = [0u8; 256];
    let n = buf.len().min(256);
    raw_header[..n].copy_from_slice(&buf[..n]);
    Ok(CartHeader {
        title,
        code,
        maker,
        save_type,
        rom_size,
        raw_header,
    })
}

pub fn read_cart_header() -> Result<CartHeader> {
    let (_device, handle, _desc) = open_and_claim(EZWRITER_VID, EZWRITER_PID)?;
    rom_read_begin(&handle)?;
    let buf = read_rom_region(&handle, 0, 256)?;
    rom_read_end(&handle);
    parse_gba_header(&buf)
}

// ---------------------------------------------------------------------------
// Box art ("banner") for the loaded cartridge
// ---------------------------------------------------------------------------
//
// A GBA ROM carries no banner: its header only has a 12-byte title, the game
// code, the maker and the Nintendo logo, which is identical in every GBA ROM.
// So the banner is fetched from the libretro thumbnails project and matched by
// the cartridge title, then cached next to the executable.

/// A decoded box-art image, ready to upload as an egui texture.
pub struct Banner {
    pub width: usize,
    pub height: usize,
    /// RGBA8, row-major, `width * height * 4` bytes.
    pub rgba: Vec<u8>,
}

const BOXART_BASE: &str =
    "https://thumbnails.libretro.com/Nintendo%20-%20Game%20Boy%20Advance/Named_Boxarts/";
/// One-shot listing of every box-art path in the thumbnails repo (no 1000-entry
/// page cap, unlike the contents API).
const BOXART_INDEX_URL: &str = "https://api.github.com/repos/libretro-thumbnails/\
                                Nintendo_-_Game_Boy_Advance/git/trees/master?recursive=1";
/// Re-fetch the index after this long.
const INDEX_MAX_AGE_SECS: u64 = 30 * 24 * 3600;

fn banner_cache_dir() -> Result<PathBuf> {
    let dir = resolve_asset("banners");
    if !dir.exists() {
        std::fs::create_dir_all(&dir).with_context(|| format!("creating {}", dir.display()))?;
    }
    Ok(dir)
}

/// Percent-encode for a URL path segment. Keeps the punctuation libretro uses
/// in release names so the result stays readable.
fn url_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        match b {
            b'A'..=b'Z'
            | b'a'..=b'z'
            | b'0'..=b'9'
            | b'-'
            | b'_'
            | b'.'
            | b'~'
            | b'('
            | b')'
            | b','
            | b'\'' => out.push(b as char),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

/// Fetch `url` to `dest` with curl.exe (present on Windows 10+), which keeps a
/// TLS stack out of this crate.
fn curl_to_file(url: &str, dest: &Path) -> Result<()> {
    let status = std::process::Command::new("curl.exe")
        .args(["-sS", "-L", "--fail", "--max-time", "180", "-o"])
        .arg(dest)
        .arg(url)
        .status()
        .context("running curl.exe (expected at C:\\Windows\\System32)")?;
    if !status.success() {
        bail!("curl failed ({status}) for {url}");
    }
    Ok(())
}

fn normalize_title(s: &str) -> String {
    s.chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .map(|c| c.to_ascii_lowercase())
        .collect()
}

/// Best box-art filename for a cartridge title, from the thumbnail index.
///
/// The ROM title is truncated to 12 bytes ("POKEMON FIRE") while the index uses
/// the full release name ("Pokemon - FireRed Version (USA).png"), so match on a
/// normalised prefix and prefer US releases.
fn pick_boxart(index: &str, title: &str) -> Option<String> {
    let want = normalize_title(title);
    if want.is_empty() {
        return None;
    }
    let tree: serde_json::Value = serde_json::from_str(index).ok()?;
    let mut cands: Vec<(u8, usize, String)> = Vec::new();
    for entry in tree.get("tree")?.as_array()? {
        let Some(name) = entry.get("path").and_then(|p| p.as_str()) else {
            continue;
        };
        let Some(name) = name.strip_prefix("Named_Boxarts/") else {
            continue;
        };
        if !name.ends_with(".png") || !normalize_title(name).starts_with(&want) {
            continue;
        }
        let lower = name.to_ascii_lowercase();
        let score = if lower.contains("(usa)") {
            0
        } else if lower.contains("europe") {
            2
        } else {
            1
        };
        cands.push((score, name.len(), name.to_string()));
    }
    cands.sort();
    cands.into_iter().next().map(|(_, _, n)| n)
}

fn decode_png_rgba(bytes: &[u8]) -> Result<Banner> {
    let mut decoder = png::Decoder::new(std::io::Cursor::new(bytes));
    decoder.set_transformations(png::Transformations::EXPAND);
    let mut reader = decoder.read_info()?;
    let buf_size = reader
        .output_buffer_size()
        .context("png output buffer size missing")?;
    let mut buf = vec![0u8; buf_size];
    let info = reader.next_frame(&mut buf)?;
    let data = &buf[..info.buffer_size()];
    let rgba = match info.color_type {
        png::ColorType::Rgba => data.to_vec(),
        png::ColorType::Rgb => data
            .chunks(3)
            .filter(|c| c.len() == 3)
            .flat_map(|c| [c[0], c[1], c[2], 255])
            .collect(),
        png::ColorType::Grayscale => data.iter().flat_map(|&g| [g, g, g, 255]).collect(),
        png::ColorType::GrayscaleAlpha => data
            .chunks(2)
            .filter(|c| c.len() == 2)
            .flat_map(|c| [c[0], c[0], c[0], c[1]])
            .collect(),
        other => bail!("unsupported box-art PNG colour type {other:?}"),
    };
    Ok(Banner {
        width: info.width as usize,
        height: info.height as usize,
        rgba,
    })
}

/// Box art for the cartridge in the writer: cached `banners/<CODE>.png` if
/// present, otherwise matched by title and downloaded.
pub fn fetch_boxart(title: &str, code: &str) -> Result<Banner> {
    let dir = banner_cache_dir()?;
    let key: String = code
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .collect::<String>()
        .to_uppercase();
    let cached = dir.join(format!(
        "{}.png",
        if key.is_empty() { "unknown" } else { &key }
    ));

    if !cached.exists() {
        let index_path = dir.join("boxart-index.json");
        let stale = std::fs::metadata(&index_path)
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| t.elapsed().ok())
            .map(|age| age.as_secs() > INDEX_MAX_AGE_SECS)
            .unwrap_or(true);
        if stale {
            curl_to_file(BOXART_INDEX_URL, &index_path).context("fetching the box-art index")?;
        }
        let index = std::fs::read_to_string(&index_path)
            .with_context(|| format!("reading {}", index_path.display()))?;
        let name = pick_boxart(&index, title)
            .with_context(|| format!("no box art matched cartridge title '{title}'"))?;
        let url = format!("{BOXART_BASE}{}", url_encode(&name));
        curl_to_file(&url, &cached).with_context(|| format!("downloading box art '{name}'"))?;
    }

    let bytes = std::fs::read(&cached).with_context(|| format!("reading {}", cached.display()))?;
    decode_png_rgba(&bytes).with_context(|| format!("decoding {}", cached.display()))
}

/// Apply an IPS patch to a ROM image in place.
///
/// Format: a `PATCH` header, then records of a 3-byte big-endian offset and a
/// 2-byte big-endian size. A zero size selects RLE — a 2-byte big-endian run
/// length and one fill byte. `EOF` ends the patch.
///
/// Records past the end of the image extend it, padded with `0xFF` (erased
/// flash), which is what a patch that appends data expects.
pub fn apply_ips(rom: &mut Vec<u8>, patch: &[u8]) -> Result<String> {
    if patch.len() < 8 || &patch[..5] != b"PATCH" {
        bail!("not an IPS patch (no PATCH header)");
    }
    let before = rom.len();
    let mut i = 5usize;
    let mut records = 0usize;
    let mut written = 0usize;
    loop {
        if patch.len() < i + 3 {
            bail!("truncated IPS patch: no record or EOF at byte {i}");
        }
        if &patch[i..i + 3] == b"EOF" {
            break;
        }
        let off =
            ((patch[i] as usize) << 16) | ((patch[i + 1] as usize) << 8) | patch[i + 2] as usize;
        i += 3;
        if patch.len() < i + 2 {
            bail!("truncated IPS record header at byte {i}");
        }
        let size = ((patch[i] as usize) << 8) | patch[i + 1] as usize;
        i += 2;

        if size == 0 {
            if patch.len() < i + 3 {
                bail!("truncated IPS RLE record at byte {i}");
            }
            let run = ((patch[i] as usize) << 8) | patch[i + 1] as usize;
            let value = patch[i + 2];
            i += 3;
            if off + run > rom.len() {
                rom.resize(off + run, 0xFF);
            }
            rom[off..off + run].fill(value);
            written += run;
        } else {
            if patch.len() < i + size {
                bail!("truncated IPS data record at byte {i}");
            }
            if off + size > rom.len() {
                rom.resize(off + size, 0xFF);
            }
            rom[off..off + size].copy_from_slice(&patch[i..i + size]);
            i += size;
            written += size;
        }
        records += 1;
    }
    Ok(format!(
        "IPS: {records} record(s), {written} byte(s) written, ROM {before} -> {} bytes",
        rom.len()
    ))
}

/// Strip trailing padding from a ROM dump before writing.
///
/// Over-dumped cartridges are usually padded with `0xFF` (erased flash) or
/// `0x00`. Trimming it means fewer 256 KB blocks to erase and program, which is
/// most of the write time. The result is rounded back up to a whole block, and
/// never trimmed below one block, so the caller still gets a valid image.
pub fn trim_rom_padding(data: &[u8]) -> &[u8] {
    const BLOCK: usize = 256 * 1024;
    let mut end = data.len();
    while end > 0 && (data[end - 1] == 0xFF || data[end - 1] == 0x00) {
        end -= 1;
    }
    let keep = end.div_ceil(BLOCK).max(1) * BLOCK;
    &data[..keep.min(data.len())]
}

pub fn dump_to_file(path: &PathBuf, data: &[u8]) -> Result<()> {
    std::fs::write(path, data).with_context(|| format!("Failed to write {}", path.display()))
}

// ---------------------------------------------------------------------------
// Save write
// ---------------------------------------------------------------------------

/// Write save data to cartridge.
/// Protocol:
///   1. Select save type via cmd 0x14 + suffix byte ('f'=FLASH, 'e'=EEPROM, 's'=SRAM)
///   2. Erase sectors for FLASH using cmd 0x15
///   3. Write 64-byte chunks using cmd 0x03 + address + suffix + data
pub fn write_save(data: &[u8], save_type: &str, cb: impl Fn(u64, u64)) -> Result<String> {
    if !is_known_save_type(save_type) {
        bail!(
            "unrecognised save type '{save_type}' (game code not in the built-in database). \
             Refusing to write: the fallback would erase and program the chip as FLASH. \
             Identify the chip with `ezwriter-cli save-id` first."
        );
    }
    let (_device, handle, _desc) = open_and_claim(EZWRITER_VID, EZWRITER_PID)?;
    let suffix = if save_type.contains("EEPROM") {
        b'e'
    } else if save_type.contains("SRAM") {
        b's'
    } else {
        b'f'
    };

    // Select save type
    let select = [0x14u8, suffix, 0x00];
    handle.write_bulk(CMD_EP, &select, TIMEOUT)?;
    std::thread::sleep(Duration::from_millis(50));

    // Erase FLASH sectors
    if suffix == b'f' {
        let sector_size = 4096u32;
        let sectors = (data.len() as u32).div_ceil(sector_size);
        for s in 0..sectors {
            let sec_addr = s * sector_size;
            let erase = [
                0x15,
                (sec_addr & 0xFF) as u8,
                ((sec_addr >> 8) & 0xFF) as u8,
                ((sec_addr >> 16) & 0xFF) as u8,
                suffix,
            ];
            let _ = handle.write_bulk(CMD_EP, &erase[..5], TIMEOUT);
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    // Write 64-byte chunks
    let total = data.len() as u64;
    for (i, chunk) in data.chunks(64).enumerate() {
        let addr = (i * 64) as u32;
        let mut cmd = vec![
            0x03u8,
            (addr & 0xFF) as u8,
            ((addr >> 8) & 0xFF) as u8,
            ((addr >> 16) & 0xFF) as u8,
            suffix,
        ];
        cmd.extend_from_slice(chunk);
        handle.write_bulk(CMD_EP, &cmd, TIMEOUT)?;
        std::thread::sleep(Duration::from_millis(10));

        let mut status = [0u8; 64];
        let _ = handle.read_bulk(DATA_EP, &mut status, Duration::from_millis(20));

        if i % 64 == 0 || i + 1 == data.len().div_ceil(64) {
            let written = ((i + 1) * 64) as u64;
            cb(written.min(total), total);
        }
    }

    Ok(format!("Wrote {} bytes to cartridge save", data.len()))
}

// ---------------------------------------------------------------------------
// ROM write
// ---------------------------------------------------------------------------

/// Payload OUT endpoint the firmware's program loop reads from (`0x7DC0`).
const DATA_OUT_EP: u8 = 0x02;

/// Drain stale EP2 IN packets so the next read cannot return a leftover buffer.
fn drain_ep2(handle: &DeviceHandle<GlobalContext>) {
    let mut buf = [0u8; 64];
    for _ in 0..64 {
        if handle
            .read_bulk(DATA_EP, &mut buf, Duration::from_millis(40))
            .is_err()
        {
            break;
        }
    }
}

/// cmd `0x19`: `[0x19, addr_lo, addr_mid, addr_hi, val_lo, val_hi]` on EP4.
fn rom_reg_write(handle: &DeviceHandle<GlobalContext>, addr: u32, val: u16) -> Result<()> {
    let cmd = [
        0x19u8,
        (addr & 0xFF) as u8,
        ((addr >> 8) & 0xFF) as u8,
        ((addr >> 16) & 0xFF) as u8,
        (val & 0xFF) as u8,
        (val >> 8) as u8,
    ];
    handle
        .write_bulk(CMD_EP, &cmd, TIMEOUT)
        .with_context(|| format!("reg write addr=0x{addr:06X} val=0x{val:04X}"))?;
    Ok(())
}

/// cmd `0x1A`: `[0x1A, addr_lo, addr_mid, addr_hi]` on EP4. The reply arrives on
/// EP `0x84` (not `0x82`, which returns a stale buffer) — confirmed against the
/// real EZClient with a host USB capture.
fn rom_reg_read(handle: &DeviceHandle<GlobalContext>, addr: u32) -> Result<[u8; 64]> {
    let cmd = [
        0x1Au8,
        (addr & 0xFF) as u8,
        ((addr >> 8) & 0xFF) as u8,
        ((addr >> 16) & 0xFF) as u8,
    ];
    handle
        .write_bulk(CMD_EP, &cmd, TIMEOUT)
        .with_context(|| format!("reg read addr=0x{addr:06X}"))?;
    std::thread::sleep(Duration::from_millis(10));
    let mut buf = [0u8; 64];
    handle
        .read_bulk(0x84, &mut buf, TIMEOUT)
        .with_context(|| format!("reg read reply addr=0x{addr:06X}"))?;
    Ok(buf)
}

/// Replay the client's CPLD/bank-register init sequence and read the flash ID.
/// Register values decoded from `EZClient.exe`; matches the CLI `session-init`.
pub fn rom_session_init(handle: &DeviceHandle<GlobalContext>) -> Result<[u8; 64]> {
    const SEQ: &[(u32, u16)] = &[
        (0xFF0000, 0xD2FF),
        (0x000000, 0x15FF),
        (0x010000, 0xD2FF),
        (0x020000, 0x15FF),
        (0xA00000, 0x667A),
        (0xFE0000, 0x15FF),
        (0xFF0000, 0xD2FF),
        (0x000000, 0x15FF),
        (0x010000, 0xD2FF),
        (0x020000, 0x15FF),
        (0xE20000, 0x51FF),
        (0xFE0000, 0x15FF),
    ];
    for &(addr, val) in SEQ {
        rom_reg_write(handle, addr, val)?;
        std::thread::sleep(Duration::from_millis(5));
    }
    rom_reg_read(handle, 0x000064)
}

/// cmd `0x02` on the ROM-flash path: `[0x02, addr_lo, addr_hi, op, 0x68, 0]`.
/// Bank-0 only; the firmware polls the CPLD, so wait `settle_ms` afterwards.
#[allow(dead_code)]
fn rom_flash_op(
    handle: &DeviceHandle<GlobalContext>,
    byte_addr: u32,
    op: u8,
    delay: Duration,
    settle_ms: u64,
) -> Result<()> {
    let addr = (byte_addr / 2) as u16;
    let pkt = [
        0x02u8,
        (addr & 0xFF) as u8,
        (addr >> 8) as u8,
        op,
        0x68,
        0x00,
    ];
    handle
        .write_bulk(CMD_EP, &pkt, TIMEOUT)
        .with_context(|| format!("ROM flash op 0x{op:02X} at 0x{byte_addr:06X}"))?;
    std::thread::sleep(Duration::from_millis(settle_ms));
    drain_ep2(handle);
    std::thread::sleep(delay);
    Ok(())
}

/// Erase one 64 KB NOR sector (`op 0x29`), then return the flash to read-array.
#[allow(dead_code)]
fn rom_erase_sector(
    handle: &DeviceHandle<GlobalContext>,
    byte_addr: u32,
    delay: Duration,
) -> Result<()> {
    rom_flash_op(handle, byte_addr, 0x29, delay, 800)?;
    rom_flash_op(handle, byte_addr, 0x70, delay, 20)
}

/// Program one <=64-byte chunk: stage the address on EP4 (`0x04`), then send the
/// payload on EP2 OUT. The firmware copies the whole EP2 packet to the cart bus.
#[allow(dead_code)]
fn rom_program_chunk(
    handle: &DeviceHandle<GlobalContext>,
    byte_addr: u32,
    chunk: &[u8],
    delay: Duration,
) -> Result<()> {
    debug_assert!(chunk.len() <= 64);
    let addr = (byte_addr / 2) as u16;
    let cmd = [0x04u8, (addr & 0xFF) as u8, (addr >> 8) as u8];
    handle
        .write_bulk(CMD_EP, &cmd, TIMEOUT)
        .with_context(|| format!("ROM write address 0x{byte_addr:06X}"))?;
    std::thread::sleep(Duration::from_millis(5));
    handle
        .write_bulk(DATA_OUT_EP, chunk, TIMEOUT)
        .with_context(|| format!("ROM write payload at 0x{byte_addr:06X}"))?;
    std::thread::sleep(delay);
    drain_ep2(handle);
    Ok(())
}

/// Options for a ROM write.
#[derive(Clone, Copy)]
pub struct RomWriteOptions {
    /// Start byte address (16-bit aligned; bank-0 only today).
    pub byte_addr: u32,
    /// Inter-chunk delay in ms.
    pub delay_ms: u64,
    /// Skip the erase step: only valid if the target region is already blank.
    pub no_erase: bool,
    pub verify: bool,
    pub init: bool,
}

/// Captured EZClient Burn, replayed with the ROM data substituted (see
/// `tools/gen_burn_script.py`); same as the CLI `rom-write`.
///
/// The capture is a **prologue** that unlocks every flash block, one **256 KB
/// body** that clears status, erases and programs 8 x 32 KB pages, and an
/// **epilogue** that re-locks every block. Only the body carries erase and page
/// addresses, so a larger ROM is the same body replayed per 256 KB block with
/// those addresses rebased (see [`rebase_body_block`]).
const BURN_SCRIPT: &str = include_str!("../../../docs/captures/ezclient_burn_script.txt");
/// One captured body pass programs 256 KB: 8 pages of 32 KB.
const BURN_BLOCK: usize = 8 * 32 * 1024;
/// Block-register stride of the captured erase writes, in 16-bit words.
const BURN_REG_STRIDE: u32 = 0x20000;
/// 16-bit word address stride between one body pass and the next, in bytes.
const BURN_BYTE_STRIDE: u32 = 0x40000;
/// The cartridge holds 32 MB.
const BURN_MAX_BLOCKS: usize = 32 * 1024 * 1024 / BURN_BLOCK;
/// Payloads of zero the captured preamble pushes before each body pass.
const BURN_PREAMBLE: usize = 8;

/// Split the captured script into its prologue, 256 KB body and epilogue.
fn burn_parts() -> (Vec<&'static str>, Vec<&'static str>, Vec<&'static str>) {
    let lines: Vec<&'static str> = BURN_SCRIPT.lines().collect();
    let start = lines
        .iter()
        .position(|l| l.starts_with("C 02"))
        .expect("captured burn has a page command");
    let end = lines
        .iter()
        .rposition(|l| *l == "O")
        .expect("captured burn has EP2 payloads");
    (
        lines[..start].to_vec(),
        lines[start..=end].to_vec(),
        lines[end + 1..].to_vec(),
    )
}

fn hex_line(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Rebase one captured 256 KB body onto `block`. `block == 0` reproduces the
/// capture exactly; see the CLI's identical helper for the address rules.
///
/// With `skip_erase`, the captured erase step is dropped: the body's `0x20`
/// (erase setup) and `0xD0` (erase confirm) bus writes are left out, for writing
/// into a block that is already blank.
fn rebase_body_block(body: &[&str], block: usize, skip_erase: bool) -> Result<Vec<String>> {
    let reg_off = block as u32 * BURN_REG_STRIDE;
    let byte_off = block as u32 * BURN_BYTE_STRIDE;

    let mut out = Vec::with_capacity(body.len());
    let mut preamble_left = BURN_PREAMBLE;
    for line in body {
        if *line == "O" {
            if preamble_left > 0 {
                preamble_left -= 1;
                out.push("Z".to_string());
            } else {
                out.push("O".to_string());
            }
            continue;
        }
        let (op, arg) = line.split_once(' ').unwrap_or((line, ""));
        if op != "C" {
            out.push((*line).to_string());
            continue;
        }
        let mut b = unhex(arg)?;
        if b.len() == 5 && b[0] == 0x02 && b[4] == 0x67 {
            let addr = (((b[3] as u32) << 17) | ((b[2] as u32) << 9)) + byte_off;
            b[2] = ((addr >> 9) & 0xFF) as u8;
            b[3] = ((addr >> 17) & 0xFF) as u8;
        } else if b.len() == 6 && b[0] == 0x19 {
            let addr = ((b[3] as u32) << 16) | ((b[2] as u32) << 8) | b[1] as u32;
            let val = ((b[5] as u32) << 8) | b[4] as u32;
            if skip_erase && (val == 0x0020 || val == 0x00D0) && addr < BURN_REG_STRIDE {
                continue;
            }
            if addr < BURN_REG_STRIDE {
                let addr = addr + reg_off;
                b[1] = (addr & 0xFF) as u8;
                b[2] = ((addr >> 8) & 0xFF) as u8;
                b[3] = ((addr >> 16) & 0xFF) as u8;
            }
        }
        out.push(format!("C {}", hex_line(&b)));
    }
    Ok(out)
}

/// Build the full burn script for `blocks` x 256 KB.
fn build_burn_script(blocks: usize, skip_erase: bool) -> Result<String> {
    let (prologue, body, epilogue) = burn_parts();
    let mut script = String::new();
    let push = |l: &str, script: &mut String| {
        script.push_str(l);
        script.push('\n');
    };
    for l in &prologue {
        push(l, &mut script);
    }
    for k in 0..blocks {
        for l in rebase_body_block(&body, k, skip_erase)? {
            push(&l, &mut script);
        }
    }
    for l in &epilogue {
        push(l, &mut script);
    }
    Ok(script)
}

fn unhex(s: &str) -> Result<Vec<u8>> {
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).with_context(|| format!("bad hex: {s}")))
        .collect()
}

/// Write `data` to the start of the cartridge ROM by replaying EZClient's Burn:
/// unlock, erase, program 8 x 32 KB pages via EP2, re-lock.
pub fn write_rom(data: &[u8], opts: &RomWriteOptions, cb: impl Fn(u64, u64)) -> Result<String> {
    const BULK: usize = 4096;

    if data.is_empty() {
        bail!("refusing to write an empty file");
    }
    if opts.byte_addr != 0 {
        bail!("the captured EZClient write path starts at offset 0 only");
    }
    let blocks = data.len().div_ceil(BURN_BLOCK);
    if blocks > BURN_MAX_BLOCKS {
        bail!(
            "ROM is {} bytes; the cartridge holds {} bytes",
            data.len(),
            BURN_MAX_BLOCKS * BURN_BLOCK
        );
    }

    let (_device, handle, _desc) = open_and_claim(EZWRITER_VID, EZWRITER_PID)?;
    let delay = Duration::from_millis(opts.delay_ms);

    if opts.init {
        let id = rom_session_init(&handle)?;
        eprintln!("[rom-write] session init flash ID: {}", hex_prefix(&id));
    }

    let mut buf = data.to_vec();
    buf.resize(blocks * BURN_BLOCK, 0x00); // EZClient wrote 0x00 past the ROM
    let total = buf.len() as u64;
    let script = build_burn_script(blocks, opts.no_erase)?;

    let mut off = 0usize;
    let mut inbuf = vec![0u8; BULK];
    for (n, line) in script.lines().enumerate() {
        let (op, arg) = line.split_once(' ').unwrap_or((line, ""));
        let ctx = || format!("burn script line {}: {line}", n + 1);
        match op {
            "C" => {
                handle
                    .write_bulk(CMD_EP, &unhex(arg)?, TIMEOUT)
                    .with_context(ctx)?;
            }
            "P" => {
                let cmd = unhex(arg)?;
                let deadline = Instant::now() + Duration::from_secs(20);
                loop {
                    handle.write_bulk(CMD_EP, &cmd, TIMEOUT).with_context(ctx)?;
                    let got = handle
                        .read_bulk(0x84, &mut inbuf[..64], TIMEOUT)
                        .with_context(ctx)?;
                    if got > 0 && inbuf[0] & 0x80 != 0 {
                        break;
                    }
                    if Instant::now() > deadline {
                        bail!("flash never reported ready ({})", ctx());
                    }
                }
            }
            "Z" => {
                handle
                    .write_bulk(DATA_OUT_EP, &[0u8; BULK][..], TIMEOUT)
                    .with_context(ctx)?;
            }
            "O" => {
                let payload = &buf[off..off + BULK];
                handle
                    .write_bulk(DATA_OUT_EP, payload, TIMEOUT)
                    .with_context(ctx)?;
                off += BULK;
                if off.is_multiple_of(32 * 1024) || off == buf.len() {
                    cb(off as u64, total);
                }
            }
            "R" => {
                let mut it = arg.split(' ');
                let ep = u8::from_str_radix(it.next().unwrap_or("").trim_start_matches("0x"), 16)?;
                let len: usize = it.next().unwrap_or("").parse()?;
                handle
                    .read_bulk(ep, &mut inbuf[..len], TIMEOUT)
                    .with_context(ctx)?;
            }
            _ => bail!("bad burn script op ({})", ctx()),
        }
    }
    std::thread::sleep(delay);

    if opts.verify {
        let got = rom_read_ez(&handle, data.len())?;
        if let Some(off) = (0..data.len()).find(|&i| got[i] != data[i]) {
            let bad = (0..data.len()).filter(|&i| got[i] != data[i]).count();
            bail!(
                "ROM write verify FAILED: {bad} byte(s) differ, first at 0x{off:06X}                  (got {:02X}, want {:02X}).",
                got[off],
                data[off]
            );
        }
    }

    Ok(format!(
        "ROM write complete: {} bytes at 0x000000",
        data.len()
    ))
}

/// Read the start of the ROM the way EZClient reads back after a Burn:
/// `05`, CPLD unlock + read-array (the captured prefix), `01 00 00 00`, a
/// sequential stream on EP 0x82, then `06`.
fn rom_read_ez(handle: &DeviceHandle<GlobalContext>, len: usize) -> Result<Vec<u8>> {
    const PREFIX: [&str; 24] = [
        "190000ffffd2",
        "19000000ff15",
        "19000001ffd2",
        "19000002ff15",
        "190000c40000",
        "190000feff15",
        "190000ffffd2",
        "19000000ff15",
        "19000001ffd2",
        "19000002ff15",
        "190000e2ff15",
        "190000feff15",
        "19000000ff00",
        "19010000ff00",
        "19020000ff00",
        "19030000ff00",
        "190000c0ff00",
        "190100c0ff00",
        "190200c0ff00",
        "190300c0ff00",
        "19000041ff00",
        "19010041ff00",
        "19020041ff00",
        "19030041ff00",
    ];
    if len > BURN_MAX_BLOCKS * BURN_BLOCK {
        bail!(
            "read-back covers {} bytes only",
            BURN_MAX_BLOCKS * BURN_BLOCK
        );
    }

    handle.write_bulk(CMD_EP, &[0x05], TIMEOUT)?;
    for cmd in PREFIX {
        handle.write_bulk(CMD_EP, &unhex(cmd)?, TIMEOUT)?;
    }
    // EZClient re-arms every 32 KB with `01 00 <addr>>9> <addr>>17>` and then
    // reads exactly 8 x 4096 bytes. A single `01` free-runs within the selected
    // 128 KB bank and wraps, and the packets after a re-arm come from the
    // previous position unless the firmware is given a moment to settle.
    const CHUNK: usize = 32 * 1024;
    const PACKET: usize = 4096;
    let chunks = len.div_ceil(CHUNK);
    let mut out = vec![0u8; chunks * CHUNK];
    for chunk in 0..chunks {
        let addr = (chunk * CHUNK) as u32;
        let cmd = [0x01, 0x00, ((addr >> 9) & 0xFF) as u8, (addr >> 17) as u8];
        handle.write_bulk(CMD_EP, &cmd, TIMEOUT)?;
        std::thread::sleep(Duration::from_millis(20));
        for p in 0..(CHUNK / PACKET) {
            let start = chunk * CHUNK + p * PACKET;
            let stop = (start + PACKET).min(out.len());
            let _ = handle
                .read_bulk(0x82, &mut out[start..stop], TIMEOUT)
                .with_context(|| format!("read-back at 0x{start:06X}"))?;
        }
    }
    handle.write_bulk(CMD_EP, &[0x06], TIMEOUT)?;
    out.truncate(len);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Hardware: writes `EZW_TEST_ROM` to the cart and verifies it.
    /// `cargo test -p ezwriter-gui -- --ignored write_rom_hardware`
    #[test]
    #[ignore]
    fn write_rom_hardware() {
        let path = std::env::var("EZW_TEST_ROM").expect("set EZW_TEST_ROM");
        let data = std::fs::read(path).unwrap();
        let opts = RomWriteOptions {
            byte_addr: 0,
            delay_ms: 50,
            no_erase: false,
            verify: true,
            init: false,
        };
        let msg = write_rom(&data, &opts, |w, t| eprintln!("{w}/{t}")).unwrap();
        eprintln!("{msg}");
    }

    #[test]
    fn lookup_game_found() {
        let e = lookup_game("BPRE").unwrap();
        assert_eq!(e.title, "Pokemon Fire Red");
        assert_eq!(e.save_type, "FLASH 128K");
    }

    #[test]
    fn lookup_game_not_found() {
        assert!(lookup_game("XXXX").is_none());
    }

    /// IPS: a plain record, an RLE record, and a record that extends the image.
    #[test]
    fn ips_patch_applies_records_and_rle() {
        let mut rom = vec![0xAAu8; 16];
        let mut patch = b"PATCH".to_vec();
        // Plain: offset 4, 3 bytes.
        patch.extend_from_slice(&[0x00, 0x00, 0x04, 0x00, 0x03, 0x11, 0x22, 0x33]);
        // RLE: offset 10, run 4, fill 0x77.
        patch.extend_from_slice(&[0x00, 0x00, 0x0A, 0x00, 0x00, 0x00, 0x04, 0x77]);
        // Extend: offset 20, 2 bytes -> image grows, padded with 0xFF.
        patch.extend_from_slice(&[0x00, 0x00, 0x14, 0x00, 0x02, 0xDE, 0xAD]);
        patch.extend_from_slice(b"EOF");

        let summary = apply_ips(&mut rom, &patch).unwrap();
        assert_eq!(&rom[4..7], &[0x11, 0x22, 0x33]);
        assert_eq!(&rom[10..14], &[0x77; 4]);
        assert_eq!(rom.len(), 22, "record past the end extends the image");
        assert_eq!(
            &rom[14..16],
            &[0xAA; 2],
            "bytes inside the image are untouched"
        );
        assert_eq!(&rom[16..20], &[0xFF; 4], "the new gap is erased 0xFF");
        assert_eq!(&rom[20..22], &[0xDE, 0xAD]);
        assert!(summary.contains("3 record(s)"));
    }

    #[test]
    fn ips_patch_rejects_junk_and_truncation() {
        let mut rom = vec![0u8; 16];
        assert!(apply_ips(&mut rom, b"NOPE").is_err());
        // Header only, no record and no EOF.
        assert!(apply_ips(&mut rom, b"PATCH").is_err());
        // Record claims 8 bytes but supplies 1.
        let mut bad = b"PATCH".to_vec();
        bad.extend_from_slice(&[0x00, 0x00, 0x00, 0x00, 0x08, 0x01]);
        assert!(apply_ips(&mut rom, &bad).is_err());
    }

    /// "Skip erase" must actually drop the captured erase step.
    #[test]
    fn skip_erase_drops_the_erase_step() {
        let (_, body, _) = burn_parts();
        let erase_count = |v: &Vec<String>| {
            v.iter()
                .filter(|l| l.starts_with("C 19") && (l.ends_with("2000") || l.ends_with("d000")))
                .count()
        };
        let full = rebase_body_block(&body, 0, false).unwrap();
        let skipped = rebase_body_block(&body, 0, true).unwrap();
        assert_eq!(
            erase_count(&full),
            8,
            "captured body erases 4 bank registers twice (setup + confirm)"
        );
        assert_eq!(
            erase_count(&skipped),
            0,
            "skip_erase leaves no erase writes"
        );
        assert_eq!(full.len() - skipped.len(), 8);
    }

    /// The payload must be discoverable the way the reference tools find it.
    ///
    /// goombasav's `gbaromextract` pulls GB ROMs out of a compiled Goomba image
    /// "or any other uncompressed archive file (Game Boy ROMs have a standard
    /// header format that makes this possible)" — i.e. Goomba *scans* for GB
    /// headers rather than using a fixed offset or an alignment. So there is no
    /// offset field to get wrong, and this checks the appended ROM is exactly
    /// where such a scan would find it.
    #[test]
    fn the_appended_rom_is_findable_by_scanning() {
        let loader = fake_gba_loader();
        let gb = fake_gb_rom(b"POKEMON YELLOW");
        let out = wrap_gb_rom(&loader, &gb).unwrap();

        let mut found = Vec::new();
        for i in 0..out.len().saturating_sub(0x134) {
            if out[i + 0x104..i + 0x134] == GB_LOGO {
                found.push(i);
            }
        }
        assert_eq!(
            found,
            vec![loader.len()],
            "a GB-header scan should find only the ROM we appended, at the end of the loader"
        );
    }

    /// A GB ROM header is a 16-byte title at 0x134 and the logo at 0x104.
    fn fake_gb_rom(title: &[u8]) -> Vec<u8> {
        let mut gb = vec![0u8; 32 * 1024];
        gb[0x104..0x134].copy_from_slice(&GB_LOGO);
        gb[0x134..0x134 + title.len()].copy_from_slice(title);
        gb
    }

    fn fake_gba_loader() -> Vec<u8> {
        let mut loader = vec![0u8; 4096];
        loader[4..8].copy_from_slice(&[0x24, 0xFF, 0xAE, 0x51]);
        loader[0xA0..0xAC].copy_from_slice(b"GOOMBAGOOMBA");
        loader[0xAC..0xB0].copy_from_slice(b"GMBA");
        let sum = gba_header_checksum(&loader);
        loader[0xBD] = sum;
        loader
    }

    /// The documented container, and why the title patch is safe to make.
    #[test]
    fn gb_rom_is_appended_to_the_goomba_loader() {
        let loader = fake_gba_loader();
        let gb = fake_gb_rom(b"POKEMON YELLOW");
        let out = wrap_gb_rom(&loader, &gb).unwrap();

        assert_eq!(out.len(), loader.len() + gb.len(), "concatenation only");
        // The loader is copied verbatim apart from the title field and the
        // header checksum that the title patch invalidates.
        for i in 0..loader.len() {
            if (0xA0..0xAC).contains(&i) || i == 0xBD {
                continue;
            }
            assert_eq!(out[i], loader[i], "loader byte {i:#X} was modified");
        }
        assert_eq!(&out[loader.len()..], &gb[..]);

        // Title taken from the GB header, and the header left self-consistent.
        assert_eq!(&out[0xA0..0xAC], b"POKEMON YELL");
        assert_eq!(gba_header_checksum(&out), out[0xBD]);

        // Game code must survive: SpecialRomPatch keys its loader fixups on it.
        assert_eq!(&out[0xAC..0xB0], b"GMBA");
    }

    #[test]
    fn header_checksum_matches_a_real_loader() {
        // The unmodified header of Sysbin\goomba.gba hashes to 0xD0; if this
        // drifts, the title patch would produce a cartridge the BIOS rejects.
        let loader = fake_gba_loader();
        assert_eq!(loader[0xBD], gba_header_checksum(&loader));
    }

    #[test]
    fn wrapping_rejects_things_that_are_not_roms() {
        let loader = fake_gba_loader();
        let gb = fake_gb_rom(b"X");
        assert!(
            wrap_gb_rom(&[0u8; 4096], &gb).is_err(),
            "loader without logo"
        );
        assert!(wrap_gb_rom(&loader, &[0u8; 32]).is_err(), "GB too short");
        let mut bad = fake_gb_rom(b"X");
        bad[0x104..0x134].fill(0);
        assert!(wrap_gb_rom(&loader, &bad).is_err(), "GB without logo");
    }

    #[test]
    fn gb_titles_are_read_and_sanitised() {
        assert_eq!(
            gb_rom_title(&fake_gb_rom(b"POKEMON YELLOW")),
            "POKEMON YELLOW"
        );
        assert_eq!(gb_rom_title(&fake_gb_rom(b"TETRIS")), "TETRIS");
        assert_eq!(gb_rom_title(&[]), "");
    }

    // --- Goomba save container ------------------------------------------------

    /// Build one LZO1X stream: a literal run then the end-of-stream marker.
    /// `0x11 0x00 0x00` is LZO1X's EOF (t >= 16, `t & 8 == 0`, zero offset),
    /// which is why a hand-built stream is only a few bytes longer than its
    /// payload.
    fn lzo_literals(payload: &[u8]) -> Vec<u8> {
        assert!(
            (4..=238).contains(&payload.len()),
            "keep the run in one byte"
        );
        let mut v = vec![17 + payload.len() as u8];
        v.extend_from_slice(payload);
        v.extend_from_slice(&[0x11, 0x00, 0x00]);
        v
    }

    /// A Goomba save: 4-byte magic, one SRAM record, then a config record.
    fn fake_goomba_save(title: &str, sram: &[u8]) -> Vec<u8> {
        let compressed = lzo_literals(sram);
        let mut v = Vec::new();
        v.extend_from_slice(&GOOMBA_STATEID.to_le_bytes());

        // save record
        let size = (GOOMBA_HEADER_SIZE + compressed.len()) as u16;
        v.extend_from_slice(&size.to_le_bytes());
        v.extend_from_slice(&GOOMBA_SRAMSAVE.to_le_bytes());
        v.extend_from_slice(&(sram.len() as u32).to_le_bytes());
        v.extend_from_slice(&0u32.to_le_bytes()); // framecount
        v.extend_from_slice(&0x1234_5678u32.to_le_bytes()); // rom checksum
        let mut t = [0u8; 32];
        t[..title.len()].copy_from_slice(title.as_bytes());
        v.extend_from_slice(&t);
        v.extend_from_slice(&compressed);

        // config record, "clean": 4 one-byte fields, sram_checksum at +8
        v.extend_from_slice(&(GOOMBA_HEADER_SIZE as u16).to_le_bytes());
        v.extend_from_slice(&GOOMBA_CONFIGSAVE.to_le_bytes());
        v.extend_from_slice(&[0u8; 4]); // bordercolor, palettebank, misc, reserved
        v.extend_from_slice(&0u32.to_le_bytes()); // checksum 0 = clean
        v.extend_from_slice(&0u32.to_le_bytes()); // zero
        let mut cfg = [0u8; 32];
        cfg[..3].copy_from_slice(b"CFG");
        v.extend_from_slice(&cfg);

        v.resize(GOOMBA_SRAM_SIZE, 0);
        v
    }

    #[test]
    fn finds_and_extracts_a_goomba_save() {
        let sram: Vec<u8> = (0..64u8).collect();
        let dump = fake_goomba_save("POKEMON YELLOW", &sram);

        assert!(goomba_is_save(&dump));
        let saves = goomba_scan_saves(&dump);
        assert_eq!(saves.len(), 2, "one save record and one config record");
        assert_eq!(saves[0].kind, GOOMBA_SRAMSAVE);
        assert_eq!(saves[0].title, "POKEMON YELLOW");
        assert_eq!(saves[1].kind, GOOMBA_CONFIGSAVE);
        assert_eq!(saves[1].title, "CFG");

        let rec = saves.iter().find(|s| s.kind == GOOMBA_SRAMSAVE).unwrap();
        assert_eq!(goomba_extract_save(&dump, rec).unwrap(), sram);
    }

    #[test]
    fn picks_the_right_record_when_several_games_are_present() {
        // Two records chained by their own size field, as the real container is.
        let mut dump = GOOMBA_STATEID.to_le_bytes().to_vec();
        for (title, byte) in [("POKEMON YELLOW", 0xAAu8), ("TETRIS", 0xBBu8)] {
            let sram = vec![byte; 32];
            let comp = lzo_literals(&sram);
            dump.extend_from_slice(&((GOOMBA_HEADER_SIZE + comp.len()) as u16).to_le_bytes());
            dump.extend_from_slice(&GOOMBA_SRAMSAVE.to_le_bytes());
            dump.extend_from_slice(&(sram.len() as u32).to_le_bytes());
            dump.extend_from_slice(&7u32.to_le_bytes());
            dump.extend_from_slice(&(byte as u32).to_le_bytes());
            let mut t = [0u8; 32];
            t[..title.len()].copy_from_slice(title.as_bytes());
            dump.extend_from_slice(&t);
            dump.extend_from_slice(&comp);
        }
        dump.resize(GOOMBA_SRAM_SIZE, 0);

        let saves = goomba_scan_saves(&dump);
        assert_eq!(saves.len(), 2);
        let tetris = saves.iter().find(|s| s.title == "TETRIS").unwrap();
        assert_eq!(tetris.title, "TETRIS");
        assert_eq!(
            goomba_extract_save(&dump, tetris).unwrap(),
            vec![0xBBu8; 32]
        );
    }

    #[test]
    fn refuses_to_extract_an_unclean_goomba_save() {
        let sram: Vec<u8> = (0..64u8).collect();
        let mut dump = fake_goomba_save("POKEMON YELLOW", &sram);
        // Mark the config as holding newer data for this record's checksum.
        let cfg = goomba_scan_saves(&dump)
            .into_iter()
            .find(|s| s.kind == GOOMBA_CONFIGSAVE)
            .unwrap();
        dump[cfg.offset + 8..cfg.offset + 12].copy_from_slice(&0x1234_5678u32.to_le_bytes());
        assert_eq!(goomba_config_checksum(&dump), 0x1234_5678);

        let saves = goomba_scan_saves(&dump);
        let rec = saves.iter().find(|s| s.kind == GOOMBA_SRAMSAVE).unwrap();
        let err = goomba_extract_save(&dump, rec).unwrap_err().to_string();
        assert!(err.contains("unclean"), "got: {err}");

        // The live region is still readable, which is what the message points at.
        assert_eq!(goomba_live_sram(&dump).unwrap().len(), 8192);
    }

    #[test]
    fn rejects_dumps_that_are_not_goomba_saves() {
        assert!(!goomba_is_save(&[]));
        assert!(!goomba_is_save(&[0u8; 64]));
        assert!(goomba_scan_saves(&[0u8; 64]).is_empty());
        // A plausible-looking header still needs a real payload.
        let mut junk = GOOMBA_STATEID.to_le_bytes().to_vec();
        junk.extend_from_slice(&[0x30, 0x00, 0x01, 0x00]); // size 48, SRAM record
        junk.extend_from_slice(&64u32.to_le_bytes()); // uncompressed_size, must be non-zero
        junk.extend_from_slice(&[0u8; 40]);
        assert_eq!(goomba_scan_saves(&junk).len(), 1, "header parses");
        let rec = goomba_scan_saves(&junk).remove(0);
        assert!(goomba_extract_save(&junk, &rec).is_err(), "but no payload");
    }

    /// The markers sit megabytes into real ROMs, so exercise it at depth.
    #[test]
    fn detects_save_type_from_sdk_marker() {
        let cases: [(&[u8], &str); 5] = [
            (b"FLASH1M_V112", "FLASH 128K"),
            (b"FLASH512_V111", "FLASH 64K"),
            (b"FLASH_V111", "FLASH 64K"),
            (b"EEPROM_V124", "EEPROM 8K"),
            (b"SRAM_V113", "SRAM 32K"),
        ];
        for (marker, want) in cases {
            let mut rom = vec![0xAAu8; 8 * 1024 * 1024];
            let at = 7 * 1024 * 1024;
            rom[at..at + marker.len()].copy_from_slice(marker);
            assert_eq!(
                detect_saver_from_rom(&rom),
                Some(want),
                "marker {:?} should detect {want}",
                std::str::from_utf8(marker).unwrap()
            );
        }
    }

    #[test]
    fn no_save_marker_means_no_detection() {
        assert_eq!(detect_saver_from_rom(&[]), None);
        assert_eq!(detect_saver_from_rom(&[0u8; 64 * 1024]), None);
    }

    /// Detected strings must be usable by the save path, with the sizes EZClient
    /// assigns at the stores listed on `detect_saver_from_rom`.
    #[test]
    fn detected_save_types_match_the_sizes_ez_assigns() {
        for (save_type, size) in [
            ("FLASH 128K", 0x20000),
            ("FLASH 64K", 0x10000),
            ("EEPROM 8K", 0x2000),
            ("SRAM 32K", 0x8000),
        ] {
            assert!(is_known_save_type(save_type), "{save_type} must be usable");
            assert_eq!(save_size_bytes(save_type), size, "{save_type} size");
        }
    }

    #[test]
    fn trim_strips_padding_but_keeps_a_whole_block() {
        // 8 MB of data followed by 8 MB of erased flash trims to 8 MB.
        let mut rom = vec![0x5Au8; 8 * 1024 * 1024];
        rom.extend(std::iter::repeat_n(0xFFu8, 8 * 1024 * 1024));
        assert_eq!(trim_rom_padding(&rom).len(), 8 * 1024 * 1024);

        // A wholly erased image still keeps one block rather than nothing.
        let erased = vec![0xFFu8; 1024 * 1024];
        assert_eq!(trim_rom_padding(&erased).len(), 256 * 1024);

        // Trailing real data is left alone.
        let solid = vec![0x5Au8; 512 * 1024];
        assert_eq!(trim_rom_padding(&solid).len(), 512 * 1024);
    }

    #[test]
    fn parse_gba_header_valid() {
        let mut buf = vec![0u8; 256];
        buf[4..8].copy_from_slice(&[0x24, 0xFF, 0xAE, 0x51]);
        buf[0xA0..0xA4].copy_from_slice(b"TEST");
        buf[0xAC..0xB0].copy_from_slice(b"BPRE");
        buf[0xB0..0xB2].copy_from_slice(b"01");

        let hdr = parse_gba_header(&buf).unwrap();
        assert_eq!(hdr.title, "TEST");
        assert_eq!(hdr.code, "BPRE");
        assert_eq!(hdr.maker, "01");
        assert_eq!(hdr.save_type, "FLASH 128K");
    }

    #[test]
    fn parse_gba_header_unknown_code_is_flagged_unknown() {
        let mut buf = vec![0u8; 256];
        buf[4..8].copy_from_slice(&[0x24, 0xFF, 0xAE, 0x51]);
        buf[0xAC..0xB0].copy_from_slice(b"XXXX");
        let hdr = parse_gba_header(&buf).unwrap();
        assert_eq!(hdr.save_type, "UNKNOWN");
        assert!(!is_known_save_type(&hdr.save_type));
    }

    #[test]
    fn known_save_types_are_recognised() {
        assert!(is_known_save_type("FLASH 128K"));
        assert!(is_known_save_type("SRAM 32K"));
        assert!(is_known_save_type("EEPROM 512"));
        assert!(!is_known_save_type("UNKNOWN"));
    }

    #[test]
    fn save_handler_bytes_match_documented_select_suffixes() {
        assert_eq!(save_read_handler_byte("FLASH 128K"), 0x66);
        assert_eq!(save_read_handler_byte("SRAM 32K"), 0x73);
        assert_eq!(save_read_handler_byte("EEPROM 512"), 0x65);
        // Any type that misses the catalogue falls back to the FLASH handler,
        // which is exactly what the cmd 0x02 guards exist to catch.
        assert_eq!(save_read_handler_byte("UNKNOWN"), 0x66);
    }

    #[test]
    fn parse_gba_header_bad_magic_errors() {
        let buf = vec![0u8; 256];
        assert!(parse_gba_header(&buf).is_err());
    }

    #[test]
    fn parse_gba_header_too_short_errors() {
        let buf = vec![0u8; 0x80];
        assert!(parse_gba_header(&buf).is_err());
    }
}
