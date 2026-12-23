# Installa la versione vecchia, la lascia aperta e lancia la nuova come fa Plancia quando si aggiorna da sola.
param($Vecchia, $Nuova, $Versione)
$ErrorActionPreference = 'Stop'
Start-Process $Vecchia -ArgumentList '/S' -Wait; $exe = (Get-Item "$env:LOCALAPPDATA\Programs\*lancia\Plancia.exe").FullName; "Prima: $((Get-Item $exe).VersionInfo.ProductVersion)"
Start-Process $exe; Start-Sleep 12; $dati = (Get-ChildItem $env:APPDATA -Directory -Filter '*lancia*' | Select-Object -First 1).FullName; "Dati: $dati"; if (!$dati) { throw 'Cartella dei dati non trovata' }
Set-Content "$dati\segno.txt" 'resta'; Set-Content "$dati\aggiornamento-atteso" $Versione -NoNewline
$t = Get-Date; Start-Process $Nuova -ArgumentList '/S', '--updated', '--force-run'
$fatto = $false; while (((Get-Date) - $t).TotalSeconds -lt 150) { Start-Sleep 3; if ((Test-Path $exe) -and (Get-Item $exe).VersionInfo.ProductVersion -like "$Versione*" -and !(Test-Path "$dati\aggiornamento-atteso") -and (Get-Process Plancia -ErrorAction SilentlyContinue | Where-Object MainWindowTitle -eq 'Plancia')) { $fatto = $true; break } }
"Dopo: $((Get-Item $exe).VersionInfo.ProductVersion), aperta: $(@(Get-Process Plancia -ErrorAction SilentlyContinue).Count), secondi: $([int]((Get-Date) - $t).TotalSeconds)"
if (!$fatto) { throw 'Aggiornamento non riuscito' }; if (!(Test-Path "$dati\segno.txt")) { throw 'Dati persi' }; 'Aggiornata in silenzio e riaperta da sola, dati intatti'
