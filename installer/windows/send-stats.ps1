# One anonymous install count from the Windows installer: version, formats, piano and agent tools yes/no.
# No id, no path, no machine name; 3 s timeout, the answer is ignored. Runs only when the
# "Send an anonymous install count" box stays ticked, and never with SDSP_NO_STATS=1.
param([string]$Version, [string]$Formats, [string]$Piano, [string]$Agent)
if ($env:SDSP_NO_STATS -and $env:SDSP_NO_STATS -ne '0') { exit 0 }
$url = $env:SDSP_STATS_URL
if (!$url) { $url = 'https://analytics.superduperai.co/e' }
$event = @{
    source = 'superduper-dsp'; platform = 'windows'; name = 'install_completed'
    version = "$Version".Substring(0, [Math]::Min(32, "$Version".Length))
    props = @{ formats = "$Formats"; salamander_taken = "$Piano"; agent = "$Agent" }
}
$body = @{ events = @($event) } | ConvertTo-Json -Depth 4 -Compress
try { Invoke-RestMethod -Uri $url -Method Post -ContentType 'application/json' -Body $body -TimeoutSec 3 | Out-Null } catch {}
exit 0
