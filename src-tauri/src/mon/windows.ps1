$ProgressPreference=$ErrorActionPreference='SilentlyContinue';[Console]::OutputEncoding=New-Object Text.UTF8Encoding $false
$P='Win32_PerfFormattedData_';$q=@{};$z=Get-Date;$u=@(gcim Win32_Processor);$n=[Environment]::ProcessorCount
for($i=0;$i -lt 100;$i++){
$o=gcim Win32_OperatingSystem;$c=@(gcim ($P+'PerfOS_Processor'));$k=gcim ($P+'PerfDisk_PhysicalDisk') -Filter "Name='_Total'"
if($i%8 -eq 0){$d=@(gcim Win32_LogicalDisk -Filter 'DriveType=3'|%{@{mount=$_.DeviceID;type=$_.FileSystem;total=$_.Size;used=$_.Size-$_.FreeSpace}});$t=@(gcim -Namespace root/wmi MSAcpi_ThermalZoneTemperature|%{@{name='acpitz';label='';c=[math]::Round($_.CurrentTemperature/10-273.15,1)}})
$g=gcim Win32_PageFileUsage|measure AllocatedBaseSize,CurrentUsage -Sum}
$w=((Get-Date)-$z).TotalSeconds;$z=Get-Date;$r=@{}
$a=@(ps|?{$_.Id}|%{$x=[double]$_.CPU;$r[$_.Id]=$x;$y=0;if($q.ContainsKey($_.Id)){$y=[math]::Max(0,100*($x-$q[$_.Id])/$w/$n)};[pscustomobject]@{pid=$_.Id;name=$_.ProcessName;cpu=[math]::Round($y,1);rss=$_.WorkingSet64}});$q=$r
$s=@{host=$env:COMPUTERNAME;os=$o.Caption;kernel=$o.Version;model=$u[0].Name;up=[int]($o.LocalDateTime-$o.LastBootUpTime).TotalSeconds
cpu=($c|?{$_.Name -eq '_Total'}).PercentProcessorTime;per=@($c|?{$_.Name -ne '_Total'}|sort {[int]$_.Name}|%{$_.PercentProcessorTime})
mem=@{total=$o.TotalVisibleMemorySize*1024;used=($o.TotalVisibleMemorySize-$o.FreePhysicalMemory)*1024};swap=@{total=$g[0].Sum*1MB;used=$g[1].Sum*1MB}
nets=@(gcim ($P+'Tcpip_NetworkInterface')|%{@{name=$_.Name;rx=$_.BytesReceivedPersec;tx=$_.BytesSentPersec}});io=@{r=$k.DiskReadBytesPersec;w=$k.DiskWriteBytesPersec}
disks=$d;temps=$t;top=@($a|sort cpu -Descending|select -First 10);big=@($a|sort rss -Descending|select -First 10)}
'@@w'+($s|ConvertTo-Json -Compress -Depth 4)
sleep 3}
'@@again'
