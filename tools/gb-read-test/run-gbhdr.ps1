param([switch]$Execute)

$cli = 'C:\Development\ez-flash-ii-usb-flasher\target\release\ezwriter-cli.exe'
$ihx = Join-Path $PSScriptRoot 'gbhdr.ihx'
$CPUCS = 32658   # 0x7F92
$RESULT = 0x1800 # 80 bytes read from GB address 0x0100..0x014F
$MARKER = 0x1900 # 0xA5 when the program finished

$img = New-Object byte[] 0x200
$len = 0
foreach ($l in Get-Content $ihx) {
  if ($l -notmatch '^:([0-9A-F]{2})([0-9A-F]{4})00([0-9A-F]*)([0-9A-F]{2})$') { continue }
  $n = [Convert]::ToInt32($Matches[1], 16); $a = [Convert]::ToInt32($Matches[2], 16)
  for ($i = 0; $i -lt $n; $i++) { $img[$a + $i] = [Convert]::ToByte($Matches[3].Substring(2 * $i, 2), 16); $len = [math]::Max($len, $a + $i + 1) }
}
"program: $len bytes"

if (-not $Execute) { "dry run: nothing sent. Re-run with -Execute to load and run it."; return }

function Poke($addr, $val) { & $cli ram-write $addr $val | Out-Null }
function Peek($addr) {
  $o = & $cli probe 160 $addr
  $hex = ($o | Where-Object { $_ -match '^\s+([0-9a-f]{2} )+' }) -join ' '
  ($hex.Trim() -split '\s+') | ForEach-Object { [Convert]::ToByte($_, 16) }
}

Poke $CPUCS 1
Poke $MARKER 0
for ($i = 0; $i -lt $len; $i++) { Poke $i $img[$i] }
Poke $CPUCS 0
Start-Sleep -Milliseconds 700

$m = (Peek $MARKER)[0]
"marker: 0x{0:X2} (0xA5 = finished)" -f $m
$r = (Peek $RESULT) + (Peek ($RESULT + 64))
$r = $r[0..79]
'0x0100: ' + (($r[0..15] | ForEach-Object { '{0:X2}' -f $_ }) -join ' ')
'0x0104 logo: ' + (($r[4..15] | ForEach-Object { '{0:X2}' -f $_ }) -join ' ') + '  (expect CE ED 66 66 CC 0D 00 0B 03 73 00 83)'
'title @0x0134: ' + ([Text.Encoding]::ASCII.GetString($r[0x34..0x43]) -replace '[^\x20-\x7E]', '.')
'cart type @0x0147: 0x{0:X2}  rom size 0x{1:X2}  ram size 0x{2:X2}' -f $r[0x47], $r[0x48], $r[0x49]
"Unplug and replug the writer USB cable to restore the vendor firmware."
