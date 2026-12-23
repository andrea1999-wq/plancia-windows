# Prova il file che si installa davvero: firma, installazione, avvio con archivio nuovo, disinstallazione.
$ErrorActionPreference = 'Stop'; New-Item -ItemType Directory -Force uscita/schermate | Out-Null
Add-Type -AssemblyName System.Windows.Forms, System.Drawing
function Schermata($n) { $b = [Windows.Forms.Screen]::PrimaryScreen.Bounds; $i = New-Object Drawing.Bitmap $b.Width, $b.Height; [Drawing.Graphics]::FromImage($i).CopyFromScreen(0, 0, 0, 0, $i.Size); $i.Save("$PWD\uscita\schermate\$n.png") }
$exe = Get-Item file/*.exe; $cer = Get-Item file/*.cer
$s = Get-AuthenticodeSignature $exe; "Prima del certificato: $($s.Status)"; if ($s.Status -in 'NotSigned', 'HashMismatch') { throw 'Installer non firmato o alterato' }
if (!$s.TimeStamperCertificate) { throw 'Manca la marca temporale' }
if ($s.SignerCertificate.Thumbprint -ne [Security.Cryptography.X509Certificates.X509Certificate2]::new($cer.FullName).Thumbprint) { throw 'Firmato con un certificato diverso' }
Import-Certificate $cer -CertStoreLocation Cert:\LocalMachine\Root | Out-Null
$i = Start-Process $exe -ArgumentList '/S' -PassThru -Wait; if ($i.ExitCode) { throw "Installer: codice $($i.ExitCode)" }
$d = (Get-Item "$env:LOCALAPPDATA\Programs\*lancia").FullName; "Installata in $d"
$bad = Get-ChildItem $d -Recurse -Include *.exe, *.dll, *.node | ForEach-Object { $x = Get-AuthenticodeSignature $_; [pscustomobject]@{ Stato = $x.Status; Chi = $x.SignerCertificate.Subject -replace ',.*'; File = $_.FullName.Substring($d.Length + 1) } }; $bad | Format-Table -AutoSize | Out-String -Width 200
if ($bad | Where-Object Stato -ne 'Valid') { throw 'File senza firma valida' }
$env:PLANCIA_DATA = "$env:RUNNER_TEMP\dati prova"
# I comandi di debug non devono aprire una porta né dare accesso all'app installata.
$p = Start-Process "$d\Plancia.exe" -ArgumentList '--remote-debugging-port=9333', '--inspect=9334' -PassThru; Start-Sleep 12
if (Get-NetTCPConnection -State Listen -LocalPort 9333, 9334 -ErrorAction SilentlyContinue) { throw 'Porta di debug aperta' }; Get-Process Plancia -ErrorAction SilentlyContinue | Stop-Process -Force; Start-Sleep 2
$env:ELECTRON_RUN_AS_NODE = '1'; "require('fs').writeFileSync('$($env:RUNNER_TEMP -replace '\\', '/')/nodo.txt','x')" | Set-Content "$env:RUNNER_TEMP\n.js"; $p = Start-Process "$d\Plancia.exe" -ArgumentList "$env:RUNNER_TEMP\n.js" -PassThru; Start-Sleep 6; if (Test-Path "$env:RUNNER_TEMP\nodo.txt") { throw 'L''app si lascia usare come Node' }; Remove-Item Env:ELECTRON_RUN_AS_NODE; Get-Process Plancia -ErrorAction SilentlyContinue | Stop-Process -Force; Start-Sleep 2
$p = Start-Process "$d\Plancia.exe" -PassThru; Start-Sleep 12; if ($p.HasExited) { throw "Plancia si è chiusa con codice $($p.ExitCode)" }; $p.Refresh(); if ($p.MainWindowTitle -ne 'Plancia') { throw "Finestra non trovata: '$($p.MainWindowTitle)'" }; Schermata 'installata-1'
$w = New-Object -ComObject WScript.Shell; $w.AppActivate($p.Id) | Out-Null; Start-Sleep 1; $w.SendKeys('password-di-prova{TAB}password-di-prova{ENTER}'); Start-Sleep 8; Schermata 'installata-2'
if (!(Test-Path "$env:PLANCIA_DATA\archivio.plancia")) { throw 'Archivio non creato: la schermata non risponde' }; if (Select-String -Path "$env:PLANCIA_DATA\archivio.plancia" -Pattern 'password-di-prova' -Quiet) { throw 'Password in chiaro' }
Get-Process Plancia | Stop-Process -Force; Start-Sleep 2
# Un app.asar modificato non deve partire.
$a = "$d\resources\app.asar"; Copy-Item $a "$env:RUNNER_TEMP\app.asar"; $b = [IO.File]::ReadAllBytes($a); $t = [Text.Encoding]::ASCII.GetBytes('Non consentito'); $h = [Text.Encoding]::GetEncoding(28591).GetString($b); $o = $h.IndexOf('Non consentito'); if ($o -lt 0) { throw 'Punto da alterare non trovato' }; $b[$o] = 88; [IO.File]::WriteAllBytes($a, $b)
$p = Start-Process "$d\Plancia.exe" -PassThru; Start-Sleep 10; $p.Refresh(); if (!$p.HasExited -and $p.MainWindowTitle -eq 'Plancia') { throw 'App alterata avviata lo stesso' }; Get-Process Plancia -ErrorAction SilentlyContinue | Stop-Process -Force; Copy-Item "$env:RUNNER_TEMP\app.asar" $a -Force; 'App alterata: non parte'
$u = Get-Item "$d\Uninstall*.exe"; Start-Process $u -ArgumentList '/S' -Wait; if (!(Test-Path "$env:PLANCIA_DATA\archivio.plancia")) { throw 'La disinstallazione ha cancellato l''archivio' }; Start-Sleep 6; if (Test-Path "$d\Plancia.exe") { throw 'Disinstallazione non riuscita' }
'Firma, installazione, avvio, protezioni e disinstallazione riusciti'
