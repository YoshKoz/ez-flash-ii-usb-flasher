# Game Boy-cartridge lezen met de EZ-Writer II — onderzoek (2026-09-29)

> **Update 2026-09-30:** gelukt. Een eigen 8051-programma heeft Pokemon Yellow volledig gedumpt (1 MB, checksums OK) op een ongemodde writer. SRAM-saves en de GB Camera lukken op 3,3 V niet. De TL;DR hieronder is de stand van vóór die test.

## TL;DR

- De EZ-Writer II leest een GB/GBC-cartridge nu **niet**: `cart-read` geeft alleen het adres terug.
- Oorzaak (afgeleid): de writer praat **GBA-timing** en GB-cartridges hebben een **andere pinbelegeling** en **5 V**.
- Er is een bron die het bijna precies beschrijft: **Mootan's pagina over de EZ(XG) Linker** (zelfde AN2131-chip). Zijn pin-map staat hieronder.
- Zonder hardware-mod kan het waarschijnlijk **alleen met eigen 8051-firmware** (of host-gestuurde poort-toggling), op **3,3 V**. Werkte bij hem voor mask-ROM-cartridges.
- **GB Camera:** bij Mootan was de Pocket Camera *niet* leesbaar zonder extra hardware-mod (pin 2). Dus eerst testen met **Pokemon Yellow**, niet met de Camera.
- Niet gevonden: een PCB-meting van jouw writer. Die is nooit gedaan (transcripts, docs en notities doorzocht).

## Spiekbriefje

### Pin-map (Mootan, EZ Linker, AN2131)

| Signaal | AN2131-pin | Opmerking |
|---|---|---|
| /WR | PC0 | |
| /RD | PC1 | |
| /CS | PC2 | GB: /CS van de SRAM (pin 5) |
| CS2 | PC3 | GBA pin 30; op een GB-cartridge is dit /RESET |
| richting AD0-15 | PC4 | H: writer stuurt naar cartridge, L: cartridge stuurt naar writer (lezen) |
| richting A16-23 | PC5 | H: cartridge stuurt naar writer (lezen), L: PA0-7 latchen en naar cartridge sturen |
| AD0-7 | PA0-7 | |
| AD8-15 | PB0-7 | |
| A16-23 → D0-7 | via PA0-7 (gelatcht) | bij GB zijn dit de **datalijnen** |
| LED groen / rood | PC6 / PC7 | |
| Buffer | 74HC245 | overal behalve de LED's |
| VDD, PHI | 3,3 V | |

### AN2131 poortregisters (geverifieerd in de TRM, blz. 265/268)

| XDATA | Register |
|---|---|
| 0x7F96 / 97 / 98 | OUTA / OUTB / OUTC |
| 0x7F99 / 9A / 9B | PINSA / PINSB / PINSC |
| 0x7F9C / 9D / 9E | OEA / OEB / OEC (1 = drive) |

De "cart bus registers" in `firmware_re_rom_write.md` zijn dus gewoon deze GPIO-poorten:
`0x7F96` = data, `0x7F97` = adres laag, `0x7F98` = control (poort C), `0x7F99` = data in, `0x7F9C`/`0x7F9D` = richting.

### Strobe-bytes uit de firmware, uitgesplitst als poort C

De bitwaarden zijn exact. De kolom "Betekenis" is mijn afleiding uit Mootan's map, niet bevestigd.

| Waarde | WR | RD | CS | CS2 | AD-richting | A16-richting | Betekenis (afgeleid) |
|---|---|---|---|---|---|---|---|
| 0x9A | 0 | 1 | 0 | 1 | 1 | 0 | schrijfpuls (/WR laag, writer stuurt) |
| 0x9B | 1 | 1 | 0 | 1 | 1 | 0 | schrijfpuls klaar |
| 0x9F | 1 | 1 | 1 | 1 | 1 | 0 | rust |
| 0xBF | 1 | 1 | 1 | 1 | 1 | 1 | rust, A16-23 in leesrichting |
| 0x89 | 1 | 0 | 0 | 1 | 0 | 0 | **leesstrobe** (/RD en /CS laag, AD naar writer) |
| 0x8B | 1 | 1 | 0 | 1 | 0 | 0 | einde lezen |
| 0x97 | 1 | 1 | 1 | 0 | 1 | 0 | CS2 laag (save-chip) |
| 0x6F | 1 | 1 | 1 | 1 | 0 | 1 | groene LED aan (PC6) |

Dit past bij Mootan's map, dus jouw writer heeft **waarschijnlijk dezelfde bedrading** (afgeleid, niet bewezen; hij beschrijft de "EZ Linker").

## Wat we zelf gemeten hebben (2026-09-29, GB-cartridge in de slot)

- `cart-info` → Title `@`, Code `@`, Maker `@`.
- `cart-read 256 4` (adres 0x100): `80 00 80 00 …`, `a0 00 …`, `c0 00 …`, `e0 00 …`.
- `cart-read 0 2`: `00 00 …`, `20 00 …`.
- Patroon: woord = woordadres (adres ÷ 2). De writer leest zijn **eigen adres** terug.
- Verklaring (afgeleid): op een GB-cartridge zijn pin 6–21 **adres-ingangen** (A0–A15). De data komt op pin 22–29, en dat zijn bij de GBA de A16–23-lijnen, die de firmware in leesmodus niet uitleest.
- `ram-read` gebruikt vendor-request **0xA3** → `STALL (command not supported)` op alle adressen. De CLI wil ook **decimale** adressen (`0x7F98` = 32664).
- `ram-write` gebruikt 0xA0 OUT (bestaat in de CLI, niet getest op poortregisters).

## Poortregisters lezen (2026-09-29, Pokemon Yellow in de slot, alleen gelezen)

- **Vendor-request 0xA0 IN werkt op de poortregisters terwijl de 8051 draait.** Commando: `ezwriter-cli probe 160 <adres-decimaal>` (leest 64 bytes vanaf dat adres). Werkt ook op interne RAM (`0x0100` geeft 8051-code) en op CPUCS (`0x7F92` = `0x42`).
- Rusttoestand:

| Register | Waarde | Betekenis |
|---|---|---|
| OUTA / OUTB / OUTC | 0x00 | |
| OEA / OEB / OEC | 0x00 | alle poorten zijn **ingangen** in rust |
| PINSA | 0x20 | |
| PINSB | 0x00 | |
| PINSC | 0x5F | PC0-PC4 = 1 (externe pull-ups), PC5 = 0, PC6 = 1, PC7 = 0 |

- Dus in rust stuurt de writer niets aan. Elke sturing gebeurt pas tijdens een commando.

### Open probleem: poort A wordt gedeeld

- Volgens Mootan zit AD0-7 op PA0-7, en A16-23 wordt vanuit **dezelfde** PA0-7 gelatcht. Bij een GB-cartridge zijn pin 22–29 (= A16-23) de **datalijnen** en pin 6–13 (= AD0-7) de **lage adreslijnen**.
- Om GB-data te lezen via PA0-7 moet het adres op pin 6–13 blijven staan terwijl PA0-7 de data draagt. Met twee 74HC245-buffers op dezelfde PA-lijn kan dat een bus-conflict geven.
- Mootan's "A16-23 → D0-7" kan ook de **externe databus van de AN2131** bedoelen (niet PA). Dan wordt de data gelezen met `MOVX` en heeft PA geen conflict. Dat is **niet bevestigd**.
- Tot dit duidelijk is, worden er **geen pinnen aangestuurd**. Veilige vervolgstap: alleen-lezen kijken of vendor-request 0xA0 ook de externe geheugenruimte (boven 0x1B40) kan lezen.

### Externe geheugenruimte lezen via 0xA0 (2026-09-30)

- `probe 160 <adres>` op 0x1B40, 0x2000, 0x7000, 0x8000, 0xC000, 0xFF00 → **0 bytes** (twee keer identiek). De USB-kern bedient alleen interne RAM (0x0000–0x1B3F) en de registers (0x7F00–0x7FFF).
- Dus: de databus-route is **niet** vanaf de PC te testen. Daarvoor moet er code in de 8051 zelf draaien (MOVX-leescycli).
- Route daarvoor: het apparaat in bootloader-modus (0547:2131) laten en een klein programma in RAM laden. De USB-kern beantwoordt 0xA0 dan zonder firmware, dus de PC kan de resultaten uit RAM teruglezen.
- Geen 8051-assembler op deze pc gevonden (sdcc, sdas8051, asem, as31, a51 niet aanwezig; ook geen Python-pakket). Handmatig assembleren van een paar opcodes kan, of een assembler installeren.

### Statische analyse van de vendor-firmware (2026-09-30)

- Methode: `tools/disasm8051.py` (`load()` + patches uit `loader_table2.bin`), alle `MOV DPTR,#imm16` gelijst per gebied. Script: `scratchpad/dptr_scan.py` (niet in de repo).
- De firmware raakt poortregisters ruim 400 keer aan: OUTC 160×, OUTA 95×, OUTB 72×, OEA 49×, PINSA 23×, OEB 18×, PINSB 2×, OEC 1×.
- **Geen enkele extern MOVX-adres.** De vier "externe" treffers (`2480`, `8E1A`, `FDA5`, `FFFF`) zijn bytepatronen, geen adressen. De cartridge wordt dus uitsluitend via poortpinnen aangestuurd.
- Leesvolgorde (uit `firmware_re_rom_write.md`): OUTA = data/A16-23, `PC5` pulst (0xBF → 0x9F) als latch-klok, OUTA/OUTB = adres, OEA wissen (PA = ingang), strobe `0x89` (/RD, /CS laag, PC4 = 0), data lezen uit PINSA. **PC5 = 1 tijdens een datalees komt niet voor.**
- Conclusie: de firmware leest pin 22–29 (bij GB = datalijnen) nooit. Het pad daarvoor bestaat op de printplaat maar wordt door de vendor-firmware niet gebruikt, dus ook niet in IDA/Ghidra te vinden in deze firmware.
- Meest consistent met Mootan's map: "A16-23 → D0-7" = de **externe databus van de AN2131**. Dat is een hypothese.
- Toolchain voor een eigen testprogramma is klaar: SDCC 4.5.0 geïnstalleerd (`C:\Program Files\SDCC\bin\sdas8051.exe`, `packihx.exe`).

### Zoektocht op schijf naar bestaande GB-lees-code (2026-09-30)

Conclusie: **er bestaat op deze pc nergens code of documentatie die een GB/GBC-cartridge leest.** De "GB-support" in de CLI/GUI is alleen Goomba-wrapping (`wrap_gb_rom`) en het uitpakken van saves uit een Goomba-container (`goomba_extract_save`).

Doorzocht:
- Origineel EZ Client: `C:\Users\yoshi\VirtualBox VMs\EZFlash-Win7x86\shared\EZ Client\` (EZClient.exe, patchDLL.dll, XSP8000Lib.dll, XTP8510Lib.dll, EZ_Mode.exe, `Sysbin\`, `USB_Drivers\`, plus `EZClient.exe.i64` en `ezwriter.sys.i64`). Strings met "GBC/GB Roms" zijn alleen bestandsfilters voor branden; geen Camera-, GBx- of dump-strings. `EZ_Mode.exe` wisselt alleen tussen EZ-Writer3- en EZ1/2-drivers.
- `docs/ezclient_feature_gaps.md` regel 269-270: "GBC/GB ROM support … is not, and never was, a cartridge dumper."
- Oudere kopie `C:\Development\YoshKoz\ez-flash-ii-usb-flasher` (114 bestanden, Python-scripts en `scratch\`) en `C:\Development\projects\gba-flash\ez-flash-usb` (oude docs): geen GB-lees-info.
- `C:\Development\YoshKoz\ezwriter-reverse` is een lege README die naar deze repo verwijst.
- Obsidian, `C:\Users\yoshi\backups` (memory-backup, drivers), dsh-sessies, Claude-transcripts: geen GB-lees-info.
- Niet doorzocht: de binaire IDA-databases zelf (`.i64`), de crashdumps van EZClient.

### Mootan's firmware ontleed: de GB-leescyclus voor deze hardware (2026-09-30)

Bron: `FlashManGBx.exe` v1.01 English (trial, alleen statisch geanalyseerd met IDA, niets uitgevoerd). Lokaal in scratchpad, **niet in de repo** (shareware, proef 1 maand; na de proef verwijderen). Wat hieronder staat zijn pin-feiten, geen kopie van zijn code.

- De exe laadt firmware met de Cypress-driver: `\\.\ezusb-%d`, ioctl `0x222014` (vendor-request 0xA0 naar CPUCS `0x7F92` = halt/run) en `0x22201C` (firmware van 8 KB downloaden).
- De exe bevat **drie** ingebedde 8 KB-images (VA `0x4318F8`, `0x4338F8`, `0x4358F8`), gekozen door twee vlaggen. Beeld A en B (en alle 8 varianten in v1.10) zijn de **GB Xchanger**-familie: een EPP-brug (data op poort B, handshake `PC4-PC7`). Niet bruikbaar voor de writer.
- **Image C (`0x4358F8`) is de directe GB-bus-firmware** en past bij Mootan's EZ-Linker-map:

| Actie | OUTC (poort C) | Toelichting |
|---|---|---|
| Init | `OEA=OEB=OEC=0xFF`, `OUTA=OUTB=0`, `OUTC=0x7F` | rust: /WR /RD /CS /CS2 hoog, PC4=1 (adres uit), PC5=1 (A16-23 → chip), PC7=0 (rode LED) |
| Adres zetten | `OUTA` = A0-A7, `OUTB` = A8-A15 | |
| **Lezen ROM** (A15=0) | `0xFD` (/RD laag) → **`MOVX A,@0x4000`** → `0x7F` | data komt via de **externe databus** van de AN2131 |
| Lezen SRAM (A15=1) | `0xF9` (/RD en /CS laag) → `MOVX A,@0x4000` → `0x7F` | |
| Schrijven (bank/MBC) | `0xDF` (data latchen, PC5=0), `0xDE` (/WR laag) of `0xDA`/`0xDB` (SRAM, ook /CS), `0xDF`, `0x7F` | |

- Dit bevestigt de hypothese: "A16-23 → D0-7" is de externe databus van de chip. Poort A wordt dus **niet** gedeeld voor lezen, er is geen conflict.
- `0xA0 IN` op extern geheugen (0x4000, 0x4001, 0x5FFF) geeft 0 bytes: de USB-kern bedient alleen interne RAM en registers. De leescyclus moet dus door code op de 8051 zelf worden uitgevoerd.

### RESULTAAT: GB-cartridge gelezen met de onaangepaste EZ-Writer II (2026-09-30)

- Pokemon Yellow in de slot. Testprogramma van 98 bytes (`tools/gb-read-test/gbdiag.asm`) op de 8051 geladen: CPUCS halt (`0x7F92` = 1), programma naar RAM via vendor-request 0xA0 OUT, CPUCS = 0. Leescyclus zoals bij Mootan (OUTC `0xFD`, `MOVX A,@0x4000`, OUTC `0x7F`), **op 3,3 V, zonder hardware-mod, alleen lezen**.
- Uitkomst voor GB-adres 0x0100–0x014F: `00 C3 AB 01 CE ED 66 66 CC 0D 00 0B 03 73 00 83 …`
  - Nintendo-logo aanwezig en correct.
  - Titel `POKEMON YELLOW`, CGB-flag `80`, SGB-flag `03`, type `1B` (MBC5+RAM+BAT), ROM `05` = 1024 KB, RAM `03`, headerchecksum `97` = berekend `97`.
- Dit bewijst: dezelfde bedrading als Mootan's EZ Linker, de databus-route (`MOVX @0x4000`) werkt, 3,3 V volstaat voor deze cartridge.
- `PINSA` tijdens de read geeft steeds het lage adresbyte terug (`00 01 02 …`): dat is de echo die `cart-read` eerder liet zien. De data komt dus alleen via de externe bus.
- Eerste poging schreef de resultaten naar `0x1800`; die werden daar niet zichtbaar (oorzaak niet onderzocht). Tweede poging schreef naar `0x1A00` (vrij RAM) en werkte.
- **Na afloop de USB-kabel van de writer los- en weer aansteken**: de vendor-firmware is overschreven (alleen in RAM).
- Snelle loader: `tools/gb-read-test/gbrun.py` (pyusb, geen 5 s per byte). `ezwriter-cli ram-write` is traag omdat de gehalte 8051 de verificatie-read niet beantwoordt (timeout).

### Volledige dump Pokemon Yellow (2026-09-30)

- **ROM: gelukt en geverifieerd.** 1.048.576 bytes, 64 banken (MBC5). Globale checksum `047C` = berekend `047C`. SHA-1 `cc7d03262ebfaf2f06772c1a480c7d9d5f4a38e1` = de bekende Pokemon Yellow (UE)-dump (uit mijn geheugen, niet opgezocht). Bestand: `C:\Users\yoshi\gb-dumps\pokemon-yellow\pokemon_yellow.gb` (buiten de repo).
- **SRAM/save: NIET gelukt op 3,3 V.** Alle vier de RAM-banken lazen als één constante byte gelijk aan het banknummer (echo van het laatst geschreven bankregister). De cartridge stuurt bij SRAM-lezen niets uit. Twee keer lezen gaf identiek resultaat, dus het is stabiel fout, geen ruis. Dat bestand is hernoemd naar `pokemon_yellow.sav.INVALID-echo-of-bank-numbers`.
- Waarschijnlijke oorzaak (afgeleid, niet gemeten): retail-GB-cartridges met batterij hebben een voedingsbewaker (type MM1026/MM1134) die de SRAM-chip-select blokkeert zolang VCC onder ongeveer 4 V zit, om de save te beschermen. Met 3,3 V op pin 1 is de SRAM dus niet toegankelijk. Dat past bij Mootan: zijn 5 V-mod (pin 1 naar 5 V) is nodig voor saves en voor de Pocket Camera.
- De save op de cartridge is niet aangeraakt: het programma weigert schrijven op adressen ≥ 0x8000 en schrijft alleen naar MBC-registers (0x0000, 0x2000, 0x3000, 0x4000).
- Betrouwbaarheid: het 8051-programma herstartte tijdens de dump 2 keer en er waren 11 commando-herhalingen. Het apparaat valt kort weg en komt terug (oorzaak onbekend: stroompiek of USB). Alle commando's zijn idempotent, dus de host herhaalt ze; de checksum bewijst dat de uitkomst klopt.
- Snelheid: 13 µs per byte in de 8051; de hele ROM in ongeveer 75 s.
- Tools: `tools/gb-read-test/gbdump.asm` (met herstart-teller: `gbboot.asm`) en `gbdump2.py`. Afhankelijkheid: Python + pyusb, SDCC (`sdas8051`, geen `.org` gebruiken).

### GB Camera (2026-09-30): niet leesbaar met de onaangepaste writer

- Cartridge erin, dezelfde 8051-leescyclus als bij de Yellow. Resultaat: **alle bytes `00`**, op elk gelezen adres (0x0000, 0x0100, 0x0134, 0x4000, 0x7FF0), bij herhaling identiek. Geen Nintendo-logo, dus ook de ROM/header is niet leesbaar. De SRAM is daarom niet geprobeerd (`tools/gb-read-test/gbcam.py` stopt zolang het cart-type niet `FC` is).
- De cartridge stuurt dus geen data uit. Dat is precies wat Mootan beschrijft voor de Pocket Camera: zonder extra mod (cartridge-pin 2 optillen en via 1 kΩ naar GND) wordt hij niet herkend of gelezen. In de writer hangt pin 2 (PHI, de klok) vast aan 3,3 V.
- Foto's zitten in SRAM en die is bij een batterijcartridge ook op 3,3 V geblokkeerd (zie Yellow). Voor de foto's zijn dus twee fysieke mods nodig: pin 1 naar 5 V en pin 2 naar GND via 1 kΩ.
- Niet uitgesloten: een slecht contact van de cartridge. Opnieuw insteken en nog eens proberen is gratis.

### GB Camera, tweede poging (2026-09-30)

- Na opnieuw insteken van de cartridge en de USB-kabel: eerst `ezwriter-cli reload` (vendor-firmware, `cart-read` antwoordt weer), daarna dezelfde `gbcam.py`-test. Dus dezelfde uitgangssituatie als bij de geslaagde Yellow-run.
- Resultaat ongewijzigd: alle bytes `00`, geen logo. De eerste poging draaide toevallig in de kale bootloader-stand (`0547:2131`) na een replug; die confound is nu uitgesloten.
- Conclusie: de camera antwoordt niet op deze leescyclus. Consistent met Mootan (pin 2 / klok). Niet uitgesloten: slecht contact van de cartridge. Een controle met de Yellow in dezelfde toestand (bevestigt dat de opstelling nog werkt) is niet gedaan.
- Tip voor de toekomst: na `gbcam.py`/`gbdump2.py` staat de chip in mijn programma. `ezwriter-cli reload` vanuit die stand kan mislukken (geen nieuwe enumeratie, ook geen OS-power-cycle). Dan is USB-kabel los/vast nodig.

### GB Camera, softwarevarianten (2026-09-30)

Zes leesvarianten in één programma (`tools/gb-read-test/gbvar.asm`, `runvar.py`), na `ezwriter-cli reload`, alleen lezen, header 0x0100–0x011F:

| Variant | Resultaat |
|---|---|
| V0 /RD laag | alle `00` |
| V1 reset-puls (PC3 laag, cartridge-pin 30) + /RD laag | `00 01 02 03 …` = echo van het adres, geen cartridge-data |
| V2 /RD en /CS laag | alle `1F` (laatst gebruikte adresbyte, busvasthouding) |
| V3 traag (langere wachttijden) | alle `1F` |
| V4 reset + /RD + /CS laag, traag | alle `1F` |
| V5 lange opstarttijd (~140 ms) | alle `1F` |

Geen enkele variant toont het Nintendo-logo. De cartridge stuurt in geen enkele variant data uit. Dus geen softwarematige omweg met de huidige bedrading; past bij Mootan (pin 2). Volgende stap is alleen hardware (pin 2 naar GND via 1 kΩ, pin 1 naar 5 V) of een GBxCart RW.

### Pokemon Crystal (MBC3, 2 MB) (2026-09-30)

- Eerste poging (cartridge net verwisseld): logo bit-voor-bit fout, titel onzin → **slecht contact**. Na schoonmaken en opnieuw insteken (USB los): header correct: `PM_CRYSTAL`, type `10` (MBC3+TIMER+RAM+BATTERY), 2 MB, 32 KB RAM, headerchecksum OK.
- ROM-dump `gbdumpgen.py` (MBC1/2/3/5 en ROM-only): globale checksum **MISMATCH** (opgeslagen `18D2`, berekend `8219`). Analyse: 125 van 128 banken zijn identiek aan bank 0. Adresbit-test (`addr.py`): A0–A13 werken, **A14 (0x4000) niet**: lezen op 0x4000 geeft dezelfde data als op 0x0000 (0x4100 = 0x0100 enz.). Dus A14 komt niet aan bij de cartridge (contactprobleem op die ene pin), waardoor de bankregio steeds bank 0 toont.
- Bij de Yellow werkte A14 wel, dus de slot-pin is in principe goed; het ligt aan het contact van déze cartridge.
- Bestanden hernoemd als onbetrouwbaar: `PM_CRYSTAL.gbc.UNVERIFIED-checksum-mismatch`, `PM_CRYSTAL.sav.INVALID-unstable-reads`.
- Les: vóór elke dump eerst een adreslijnentest doen (`addr.py`): 0x4000 moet anders zijn dan 0x0000.

### Volgende stappen (nog niet gedaan)

1. Volledige ROM-dump: MBC5-bankselectie schrijven (OUTC-reeks `0xDF`, `0xDE`, `0xDF`, `0x7F`) en 16 KB-banken lezen (0x4000–0x7FFF). Programma blijft geladen en pollt een mailbox in RAM; de PC leest per keer een blok (RAM is maar ~7 KB).
2. SRAM/save lezen (A15=1: OUTC `0xF9`, eerst RAM-enable `0x0A` naar 0x0000, RAM-bank naar 0x4000).
3. GB Camera: bij Mootan pas leesbaar na pin-2-mod. Eerst de header lezen (cart type moet `FC` zijn), dan SRAM proberen. Nooit schrijven.
4. Eventueel als `gb-dump` subcommando in de Rust-CLI en GB Camera-viewer bouwen.

## Bronnen en wat ze zeggen

- **GBAtemp "Ez-Writer II USB Cable question"** (2015): de EZ-Writer II dumpt GBA-saves en ROMs. "Hardware mod for certain versions of the linker/cradle to dump GB/GBC, but no software option." Link naar Mootan.
- **GBAtemp "Modify the EZ-Flash Omega as a GB/GBC linker?"** (2019): de "GB Bridge" **drukt de fysieke schakelaar in de GBA in** (3 V ↔ 5 V) en heeft mogelijk spanningsomzetting.
- **AntonioND/gba-switch-to-gbc**: de schakelaar in de slot kiest VDD3 of VDD5; in 8-bit-modus 5 V en /CS op **pin 5**; pin 30 (CS2) wordt door de GB-chip als /RESET gelezen.
- **Mootan's Room** — "EZ(XG) Linker met FlashManager for GBx" (`http://mootan.hg.to/fmgbx/ez_fmgbx.html`, alleen HTTP, EUC-JP). Lokale kopie (niet in git): `docs/research/mootan/`. Inhoud:
  - Level 1-mod: cartridge-pin 1 → 5 V (uit de 3-pins regulator), pin 31 → PC6.
  - Level 2: pin 1 via schakelaar 5 V / 3,3 V, pin 31 via diode → PC6, waarschuwings-LED.
  - Zonder mod: "sommige mask-ROM-GB-cartridges werken ook op 3,3 V; ik heb het met mijn eigen cartridges geprobeerd en het lukte. Risico: cartridge kan beschadigen of lezen mislukt."
  - Extra mod voor o.a. de **Pocket Camera**: cartridge-pin 2 optillen en via 1 kΩ naar GND.
  - Geen mod nodig voor de firmware-kant: hij gebruikt eigen EZ-USB-driver + zijn shareware "FlashManager for GBx".
- **AN2131/AN21xx TRM** (Keil, PDF 334 blz.): chip is **3,3 V**; poortregisters zoals hierboven. 5V-tolerantie niet gevonden.
- **insideGadgets GBxCart RW / FlashGBX**: kant-en-klare route (FlashGBX kan ook GB Camera-foto's decoderen, alleen met ondersteunde hardware).

## Wat we niet weten

- Of jouw EZ-Writer II exact dezelfde bedrading heeft als de EZ Linker van Mootan.
- Of een 5 V-GB-cartridge op 3,3 V betrouwbaar leest (bij Mootan wel, bij mask-ROM's).
- Of de MBC/sensor van de GB Camera op 3,3 V werkt (Mootan: Pocket Camera vereiste extra mod).
- Of vendor-request 0xA0 IN de poortregisters kan lezen terwijl de 8051 draait (nog niet getest; `ram-read` gebruikt 0xA3 en stalt).

## Volgende stappen

1. Eerst zoeken naar een **veilige, alleen-lezen** manier om poortregisters te lezen (0xA0 IN met `probe`-achtige aanroep).
2. Dan een eerste header-read (0x100–0x14F) met GB-timing op **Pokemon Yellow** (mask-ROM). Nooit eerst op de GB Camera.
3. Pas als dat werkt: MBC-banking en een volledige dump. Daarna pas de Camera overwegen (pin 2 = fysieke mod).
4. Alternatief zonder risico: GBxCart RW (~€30–40, schatting, niet opgezocht) + FlashGBX.

## Risico

- 3,3 V op een 5 V-cartridge kan de cartridge beschadigen.
- Poorten aansturen zonder kloppende pin-map kan bus-conflicten geven op de writer.
- Firmware in RAM laden is omkeerbaar (uitpluggen wist het).

## Waarom het eigen 8051-programma ~2x/min herstart (Ghidra, 2026-10-15)

- Vendor-firmware (`tusbez.bin` + `loader_table2.bin`) is gebouwd op de Cypress EZ-USB Frameworks: `0x0F32` main-loop, `0x0C41` SetupCommand (standaard EP0-requests), `0x1553` EZUSB_Discon.
- `0x1553` zet in USBCS (`0x7FD6`) **RENUM=1** en reconnect (DISCON, 1500 ms wachten). Vanaf dan beantwoordt de USB-core geen standaard EP0-requests meer zelf: de 8051 moet dat doen.
- Ons GB-programma (`gbboot.asm`) vervangt die firmware maar zet nergens USBCS terug en heeft geen EP0-handler. Alleen `0xA0` (altijd door de core afgehandeld) werkt nog.
- Gevolg (INFERRED): elke standaard request van Windows/WinUSB loopt vast -> host reset de poort -> device valt kort weg. Past bij "device drops briefly".
- Te testen: aan het begin van `start` RENUM wissen (`USBCS &= ~0x02`), zodat de core standaard requests weer zelf beantwoordt. Let op: na een bus-reset meldt het device zich dan als `0547:2131`; `reconnect()` in `gbdump2.py` zoekt alleen `0548:1005`.
- Ghidra-project met benaamde functies: `C:\Tools\RE\ezflash-runtime\EZRuntime.gpr` (decompile: `tusbez_runtime.c` ernaast). Commandtabel op `0x0736` komt exact overeen met `docs/firmware_re_rom_write.md`; geen verborgen commando's.
