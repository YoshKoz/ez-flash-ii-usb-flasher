//! JSON-lines bridge for the WinUI front end.
//!
//! Reads one request object per stdin line, e.g. `{"id":1,"cmd":"detect"}`, and
//! answers on stdout with zero or more `progress`/`log` events followed by one
//! final `{"id":1,"ok":true,"result":{..}}` or `{"id":1,"ok":false,"error":".."}`.
//! Requests run one at a time, so the hardware is never driven concurrently.
//!
//! All device logic is the egui GUI's hardware-verified `device.rs`, compiled in
//! unchanged; this file only maps requests onto it, mirroring `app.rs`.

#[allow(dead_code)]
#[path = "../../ezwriter-gui/src/device.rs"]
mod device;

use anyhow::{Context, Result, anyhow, bail};
use serde_json::{Value, json};
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};

struct Out {
    id: u64,
}

impl Out {
    fn emit(&self, v: Value) {
        let mut o = std::io::stdout().lock();
        let _ = writeln!(o, "{v}");
        let _ = o.flush();
    }
    fn progress(&self, done: u64, total: u64) {
        self.emit(json!({"id": self.id, "event": "progress", "done": done, "total": total}));
    }
    fn log(&self, msg: &str) {
        self.emit(json!({"id": self.id, "event": "log", "message": msg}));
    }
}

fn main() {
    let stdin = std::io::stdin();
    for line in stdin.lock().lines() {
        let Ok(line) = line else { break };
        if line.trim().is_empty() {
            continue;
        }
        let req: Value = match serde_json::from_str(&line) {
            Ok(v) => v,
            Err(e) => {
                Out { id: 0 }
                    .emit(json!({"id": 0, "ok": false, "error": format!("bad request: {e}")}));
                continue;
            }
        };
        let out = Out {
            id: req["id"].as_u64().unwrap_or(0),
        };
        let reply = match handle(&req, &out) {
            Ok(result) => json!({"id": out.id, "ok": true, "result": result}),
            Err(e) => json!({"id": out.id, "ok": false, "error": format!("{e:#}")}),
        };
        out.emit(reply);
    }
}

fn s<'a>(req: &'a Value, key: &str) -> Result<&'a str> {
    req[key]
        .as_str()
        .ok_or_else(|| anyhow!("missing string field '{key}'"))
}

fn b(req: &Value, key: &str) -> bool {
    req[key].as_bool().unwrap_or(false)
}

fn handle(req: &Value, out: &Out) -> Result<Value> {
    match s(req, "cmd")? {
        "detect" => detect(),
        "init" => init(out),
        "reset_cart" => {
            device::reset_cartridge()?;
            Ok(json!({"message": "Cartridge reset."}))
        }
        "eject" => Ok(json!({"message": device::eject_safely()?})),
        "cart_info" => Ok(header_json(&device::read_cart_header()?)),
        "boxart" => boxart(s(req, "title")?, s(req, "code")?),
        "save_info" => {
            let t = s(req, "save_type")?;
            Ok(json!({"known": device::is_known_save_type(t), "size": device::save_size_bytes(t)}))
        }
        "rom_inspect" => rom_inspect(Path::new(s(req, "path")?), out),
        "dump_rom" => dump_rom(req, out),
        "write_rom" => write_rom(req, out),
        "read_save" => read_save(req, out),
        "write_save" => write_save(req, out),
        "rom_check" => rom_check(req, out),
        "ram_check" => ram_check(s(req, "mode")?, out),
        "wrap_nes" => wrap_nes(req, out),
        other => bail!("unknown command '{other}'"),
    }
}

/// Deterministic test pattern, so a later battery check can verify without a stored copy.
fn pattern(len: usize, seed: u32) -> Vec<u8> {
    let mut x = seed;
    (0..len)
        .map(|_| {
            x = x.wrapping_mul(1_103_515_245).wrapping_add(12_345);
            (x >> 16) as u8
        })
        .collect()
}

/// EZClient "ROM Check": write a pattern over the flash and read it back. Destroys all ROMs.
fn rom_check(req: &Value, out: &Out) -> Result<Value> {
    let mb = req["size_mb"].as_u64().unwrap_or(32).clamp(1, 32) as usize;
    let data = pattern(mb * 1024 * 1024, 0x455A_524F);
    let opts = device::RomWriteOptions {
        byte_addr: 0,
        delay_ms: 50,
        no_erase: false,
        verify: true,
        init: false,
    };
    out.log(&format!(
        "ROM check: writing and verifying a {mb} MB test pattern"
    ));
    let msg = device::write_rom(&data, &opts, |done, tot| out.progress(done, tot))?;
    Ok(json!({"message": format!("ROM check OK ({mb} MB). {msg}")}))
}

const RAM_CHECK_TYPE: &str = "SRAM 64K";

fn read_sram(out: &Out) -> Result<Vec<u8>> {
    let sz = device::save_size_bytes(RAM_CHECK_TYPE);
    let mut all = Vec::with_capacity(sz);
    for offset in (0..sz as u32).step_by(0x1000) {
        all.extend(device::read_save_with_type(
            offset,
            64,
            RAM_CHECK_TYPE,
            true,
        )?);
        out.progress(all.len() as u64, sz as u64);
    }
    Ok(all)
}

/// EZClient "RAM Check" (write + read back now) and "Battery Check" (write now,
/// check after the cartridge has been unpowered). All modes destroy the save.
fn ram_check(mode: &str, out: &Out) -> Result<Value> {
    let sz = device::save_size_bytes(RAM_CHECK_TYPE);
    let expect = pattern(sz, 0x5352_414D);
    if mode == "check" || mode == "battery_write" {
        device::write_save(&expect, RAM_CHECK_TYPE, |done, tot| out.progress(done, tot))?;
        if mode == "battery_write" {
            return Ok(
                json!({"message": "Battery test data written. Remove the cartridge, wait, reinsert, then run Check Data."}),
            );
        }
    } else if mode != "battery_check" {
        bail!("unknown ram_check mode '{mode}'");
    }
    let got = read_sram(out)?;
    let bad = got.iter().zip(&expect).filter(|(a, b)| a != b).count()
        + expect.len().saturating_sub(got.len());
    if bad == 0 {
        Ok(json!({"message": format!("RAM check OK ({} KB)", sz / 1024)}))
    } else {
        bail!("RAM check failed: {bad} of {sz} bytes differ")
    }
}

/// PocketNES image: loader followed by one 48-byte romheader + .nes file per game.
/// Header layout from the PocketNES menu maker: name[32], filesize, flags, follow, reserved.
fn wrap_nes(req: &Value, out: &Out) -> Result<Value> {
    let loader = std::fs::read(s(req, "loader")?).context("reading pocketnes.gba")?;
    let dest = PathBuf::from(s(req, "out")?);
    let roms = req["roms"].as_array().context("missing 'roms'")?;
    let mut img = loader;
    for r in roms {
        let p = PathBuf::from(r.as_str().context("rom path")?);
        let data = std::fs::read(&p).with_context(|| format!("reading {}", p.display()))?;
        if !data.starts_with(b"NES\x1a") {
            bail!("{} is not an iNES file", p.display());
        }
        let mut name = [0u8; 32];
        let stem = p
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        for (d, c) in name
            .iter_mut()
            .take(31)
            .zip(stem.bytes().filter(u8::is_ascii))
        {
            *d = c;
        }
        img.extend_from_slice(&name);
        img.extend_from_slice(&(data.len() as u32).to_le_bytes());
        img.extend_from_slice(&[0u8; 12]);
        img.extend_from_slice(&data);
        out.log(&format!("Added NES ROM '{stem}' ({} bytes)", data.len()));
    }
    std::fs::write(&dest, &img).with_context(|| format!("writing {}", dest.display()))?;
    Ok(
        json!({"message": format!("PocketNES image written: {} ({} bytes)", dest.display(), img.len()), "path": dest}),
    )
}

fn mode_str(m: &device::DeviceMode) -> &'static str {
    match m {
        device::DeviceMode::Bootloader => "bootloader",
        device::DeviceMode::Active => "active",
        device::DeviceMode::None => "none",
    }
}

fn header_json(h: &device::CartHeader) -> Value {
    let db = device::lookup_game(&h.code);
    json!({
        "title": h.title,
        "code": h.code,
        "maker": h.maker,
        "save_type": h.save_type,
        "save_known": device::is_known_save_type(&h.save_type),
        "save_size": device::save_size_bytes(&h.save_type),
        "rom_size": h.rom_size,
        "db_title": db.map(|d| d.title),
    })
}

fn detect() -> Result<Value> {
    let mode = device::detect_mode();
    let mut r = json!({"mode": mode_str(&mode)});
    if matches!(mode, device::DeviceMode::Active) {
        match device::read_cart_header() {
            Ok(h) => r["header"] = header_json(&h),
            Err(e) => r["header_error"] = json!(format!("{e:#}")),
        }
    }
    Ok(r)
}

fn init(out: &Out) -> Result<Value> {
    let t1 = device::resolve_asset("loader_table1.bin");
    let t2 = device::resolve_asset("loader_table2.bin");
    if !t1.exists() || !t2.exists() {
        bail!(
            "firmware loader tables not found: place loader_table1.bin and loader_table2.bin \
             next to ezwriter-bridge.exe"
        );
    }
    out.log(&device::init_exact(&t1, &t2)?);
    // Same settle time as the egui app: the writer re-enumerates after the upload.
    std::thread::sleep(std::time::Duration::from_secs(5));
    detect()
}

fn boxart(title: &str, code: &str) -> Result<Value> {
    let banner = device::fetch_boxart(title, code)?;
    let key: String = code
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .collect::<String>()
        .to_uppercase();
    let path = device::resolve_asset("banners").join(format!(
        "{}.png",
        if key.is_empty() { "unknown" } else { &key }
    ));
    let path = std::fs::canonicalize(&path).unwrap_or(path);
    Ok(json!({"path": path, "width": banner.width, "height": banner.height}))
}

fn find_goomba_loader() -> Option<PathBuf> {
    let mut c: Vec<PathBuf> = Vec::new();
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
    {
        c.push(dir.join("goomba.gba"));
        c.push(dir.join("firmware/goomba.gba"));
    }
    c.push(PathBuf::from("goomba.gba"));
    c.push(PathBuf::from("firmware/goomba.gba"));
    c.into_iter().find(|p| p.is_file())
}

/// Mirrors `app.rs::set_rom`: wrap GB/GBC with Goomba, then detect the save library.
fn rom_inspect(path: &Path, out: &Out) -> Result<Value> {
    let ext = path
        .extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    let mut source = path.to_path_buf();
    let mut wrapped_from = Value::Null;
    if ext == "gb" || ext == "gbc" {
        let loader_path = find_goomba_loader().context(
            "Game Boy ROM selected but goomba.gba was not found next to ezwriter-bridge.exe; \
             writing the raw ROM would not run",
        )?;
        let loader = std::fs::read(&loader_path)?;
        let gb = std::fs::read(path)?;
        let wrapped = device::wrap_gb_rom(&loader, &gb).context("Goomba wrap failed")?;
        // Beside the source ROM, as the egui app does (writes outside can hit os error 5).
        let dest = path.with_extension("goomba.gba");
        std::fs::write(&dest, &wrapped).with_context(|| format!("writing {}", dest.display()))?;
        let title = device::gb_rom_title(&gb);
        let desc = format!(
            "{title} [{}] - Goomba {} + ROM {} bytes",
            ext.to_uppercase(),
            loader.len(),
            gb.len()
        );
        out.log(&format!(
            "Wrapped {} ROM '{title}' -> {} bytes",
            ext.to_uppercase(),
            wrapped.len()
        ));
        wrapped_from = json!(desc);
        source = dest;
    }
    let data = std::fs::read(&source).with_context(|| format!("reading {}", source.display()))?;
    let save_type = device::detect_saver_from_rom(&data);
    Ok(json!({
        "source": source,
        "size": data.len(),
        "wrapped_from": wrapped_from,
        "save_type": save_type,
        "save_size": save_type.map(device::save_size_bytes),
    }))
}

fn dump_rom(req: &Value, out: &Out) -> Result<Value> {
    let path = PathBuf::from(s(req, "path")?);
    let total = req["size"].as_u64().context("missing 'size'")?;
    let session = device::CartSession::open().context("failed to open cart session")?;
    session.dump_rom_stream(&path, total, 0, b(req, "confirm"), |done, tot| {
        out.progress(done, tot);
        Ok(())
    })?;
    out.progress(total, total);
    Ok(json!({"message": format!("[OK] ROM dump: {} MB", total / (1024 * 1024))}))
}

fn write_rom(req: &Value, out: &Out) -> Result<Value> {
    let path = PathBuf::from(s(req, "path")?);
    let opts = device::RomWriteOptions {
        byte_addr: req["addr"].as_u64().unwrap_or(0) as u32,
        delay_ms: req["delay_ms"].as_u64().unwrap_or(50),
        no_erase: b(req, "no_erase"),
        verify: b(req, "verify"),
        init: b(req, "init"),
    };
    let mut data = std::fs::read(&path).with_context(|| format!("reading {}", path.display()))?;
    if b(req, "trim") {
        let keep = device::trim_rom_padding(&data).len();
        out.log(&format!("Trim ROM: {} -> {keep} bytes", data.len()));
        data.truncate(keep);
    }
    // Patch after trimming so patched bytes are never trimmed away.
    if let Some(ips) = req["ips"].as_str().filter(|p| !p.is_empty()) {
        let patch = std::fs::read(ips).context("reading IPS patch")?;
        out.log(&device::apply_ips(&mut data, &patch).context("IPS patch")?);
    }
    let total = data.len() as u64;
    let msg = device::write_rom(&data, &opts, |done, tot| out.progress(done, tot))?;
    out.progress(total, total);
    Ok(json!({"message": msg}))
}

/// Mirrors `app.rs::show_read_save`, including the refusal to guess an unknown type.
fn read_save(req: &Value, out: &Out) -> Result<Value> {
    let path = PathBuf::from(s(req, "path")?);
    let save_type = s(req, "save_type")?;
    let confirm = b(req, "confirm");
    if !device::is_known_save_type(save_type) {
        bail!(
            "save chip type is unknown ('{save_type}'). Refusing to guess: the fallback path can \
             lock the cartridge CPLD until the device is replugged. Run `ezwriter-cli save-id`."
        );
    }
    let sz = device::save_size_bytes(save_type);
    let all = if save_type.contains("FLASH") && sz == 128 * 1024 {
        device::read_flash128_save(confirm, |done, tot| out.progress(done, tot))?
    } else {
        let mut all = Vec::with_capacity(sz);
        for offset in (0..sz as u32).step_by(0x1000) {
            let data = device::read_save_with_type(offset, 64, save_type, confirm).with_context(|| {
                format!("save read aborted at offset 0x{offset:X} after {} of {sz} bytes; no file was written", all.len())
            })?;
            all.extend(data);
            out.progress(all.len() as u64, sz as u64);
        }
        all
    };
    if device::goomba_is_save(&all) {
        out.log(&format!(
            "Goomba save detected ({} game record(s))",
            device::goomba_scan_saves(&all).len()
        ));
        return Ok(json!({"message": device::dump_goomba_saves(&path, &all)?}));
    }
    device::validate_save_dump(&all, save_type)?;
    device::dump_to_file(&path, &all)?;
    Ok(json!({"message": format!("[OK] Save dump: {} bytes", all.len())}))
}

fn write_save(req: &Value, out: &Out) -> Result<Value> {
    let path = PathBuf::from(s(req, "path")?);
    let save_type = s(req, "save_type")?;
    let data = std::fs::read(&path).with_context(|| format!("reading {}", path.display()))?;
    let total = data.len() as u64;
    let msg = device::write_save(&data, save_type, |done, tot| out.progress(done, tot))?;
    out.progress(total, total);
    Ok(json!({"message": msg}))
}
