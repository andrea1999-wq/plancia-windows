# Prova l'installer della versione Rust: installazione silenziosa, avvio, archivio nuovo, disinstallazione. La firma si mette dopo, sul PC di chi pubblica.
$ErrorActionPreference = 'Stop'; New-Item -ItemType Directory -Force uscita/schermate | Out-Null; Add-Type -AssemblyName System.Windows.Forms, System.Drawing
function Schermata($n) { $b = [Windows.Forms.Screen]::PrimaryScreen.Bounds; $i = New-Object Drawing.Bitmap $b.Width, $b.Height; [Drawing.Graphics]::FromImage($i).CopyFromScreen(0, 0, 0, 0, $i.Size); $i.Save("$PWD\uscita\schermate\$n.png") }
$exe = Get-Item uscita/Plancia-Installa-*.exe; '{0:n1} MB' -f ($exe.Length / 1MB)
$i = Start-Process $exe -ArgumentList '/S' -PassThru -Wait; if ($i.ExitCode) { throw "Installer: codice $($i.ExitCode)" }
$d = "$env:LOCALAPPDATA\Plancia"; Get-ChildItem $d -Recurse -File | ForEach-Object { '{0,8:n1} MB  {1}' -f ($_.Length / 1MB), $_.FullName.Substring($d.Length + 1) }
foreach ($f in 'plancia.exe', 'wireproxy.exe', 'LICENZE.txt') { if (!(Test-Path "$d\$f")) { throw "Manca $f" } }
$a = "$env:APPDATA\it.plancia.app\archivio.plancia"; if (Test-Path $a) { throw 'Archivio già presente: prova non valida' }
$p = Start-Process "$d\plancia.exe" -PassThru; Start-Sleep 12; $p.Refresh(); Schermata 'installata-1'; if ($p.HasExited) { throw "Plancia si è chiusa con codice $($p.ExitCode)" }; if ($p.MainWindowTitle -ne 'Plancia') { throw "Finestra non trovata: '$($p.MainWindowTitle)'" }
$w = New-Object -ComObject WScript.Shell; $w.AppActivate($p.Id) | Out-Null; Start-Sleep 1; $w.SendKeys('password-di-prova{TAB}password-di-prova{ENTER}'); Start-Sleep 8; Schermata 'installata-2'
if (!(Test-Path $a)) { throw 'Archivio non creato: la schermata non risponde' }; if (Select-String -Path $a -Pattern 'password-di-prova' -Quiet) { throw 'Password in chiaro' }
Stop-Process -Id $p.Id -Force; Start-Sleep 2; Start-Process "$d\uninstall.exe" -ArgumentList '/S' -Wait; Start-Sleep 6; if (Test-Path "$d\plancia.exe") { throw 'Disinstallazione non riuscita' }; if (!(Test-Path $a)) { throw 'La disinstallazione ha cancellato l''archivio' }
'Installazione, avvio e disinstallazione riusciti'

# Aggiornamento come lo fa l'app: sopra la versione di prima, in silenzio, poi Plancia si riapre da sola con lo stesso archivio.
if ($env:PRIMA) {
  $old = Get-Item prima/*.exe; $i = Start-Process $old -ArgumentList '/S' -PassThru -Wait; if ($i.ExitCode) { throw "Versione di prima: codice $($i.ExitCode)" }; $v0 = (Get-Item "$d\plancia.exe").VersionInfo.ProductVersion; $h = (Get-FileHash $a).Hash
  Start-Process $exe -ArgumentList '/S', '/R', '/UPDATE'; $q = $null; foreach ($n in 1..60) { Start-Sleep 1; $q = Get-Process plancia -ErrorAction SilentlyContinue | Where-Object MainWindowTitle -eq 'Plancia'; if ($q) { break } }
  $v1 = (Get-Item "$d\plancia.exe").VersionInfo.ProductVersion; Schermata 'aggiornata'; "da $v0 a $v1"; if (!$q) { throw 'Plancia non si è riaperta dopo l''aggiornamento' }; if ($v0 -eq $v1 -or $v1 -ne ($exe.BaseName -replace '^Plancia-Installa-')) { throw 'Versione non cambiata' }; if ((Get-FileHash $a).Hash -ne $h) { throw 'Archivio cambiato' }
  $q | Stop-Process -Force; 'Aggiornamento riuscito'
}
