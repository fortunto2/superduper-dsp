# Fetch the default SuperDuper Piano library for the current user.
& {
    $ErrorActionPreference = 'Stop'
    $commit = '3382bf9496bba2486f5ab0de55a264d1dfc38404'
    $sha256 = 'f36bef84632067387909ba03064daee6e81afdea3f93526c4ee56a22e12613ba'
    $url = "https://codeload.github.com/sfzinstruments/SalamanderGrandPiano/tar.gz/$commit"
    $root = $env:SUPERDUPER_PIANO_ROOT
    if (!$root) { $root = Join-Path $env:USERPROFILE 'Music\SFZ' }
    $dest = Join-Path $root 'SalamanderGrandPiano'
    $sfz = 'Salamander Grand Piano V3.sfz'
    $archive = Join-Path $root ".SalamanderGrandPiano-$commit.tar.gz"

    # One anonymous count at the end: pack id, ok / present / failed. No id, no path; 3 s
    # timeout, the answer is ignored. Opt out: SDSP_NO_STATS=1 (see "What we count" in INSTALL.md).
    $result = 'failed'
    try {
    if (Test-Path -LiteralPath (Join-Path $dest $sfz) -PathType Leaf) {
        Write-Host "Already installed: $dest\$sfz"
        $result = 'present'
    } else {
        if (Test-Path -LiteralPath $dest) { throw "Move the incomplete pack aside first: $dest" }
        [IO.Directory]::CreateDirectory($root) | Out-Null
        Write-Host 'Downloading Salamander Grand Piano V3 (~715 MB)...'
        curl.exe -fL --progress-bar -C - -o $archive $url
        if ($LASTEXITCODE -eq 33) {
            Write-Host 'Server declined resume. Restarting download.'
            curl.exe -fL --progress-bar -o $archive $url
        }
        if ($LASTEXITCODE) { throw "Download failed ($LASTEXITCODE). Run again to resume." }
        if ((Get-FileHash -LiteralPath $archive -Algorithm SHA256).Hash -ne $sha256) {
            Remove-Item -LiteralPath $archive
            throw 'SHA-256 mismatch. Discarded archive.'
        }

        $stage = Join-Path $root ('.piano.' + [guid]::NewGuid())
        [IO.Directory]::CreateDirectory($stage) | Out-Null
        try {
            tar.exe -xzf $archive -C $stage --strip-components=1
            if ($LASTEXITCODE -or !(Test-Path -LiteralPath (Join-Path $stage $sfz) -PathType Leaf)) {
                throw 'Pack extraction failed.'
            }
            Move-Item -LiteralPath $stage -Destination $dest
        } finally {
            if (Test-Path -LiteralPath $stage) { Remove-Item -LiteralPath $stage -Recurse -Force }
        }
        Remove-Item -LiteralPath $archive
        $result = 'ok'
        Write-Host "Installed: $dest\$sfz"
    }
    } finally {
        if (!$env:SDSP_NO_STATS -or $env:SDSP_NO_STATS -eq '0') {
            $url = $env:SDSP_STATS_URL
            if (!$url) { $url = 'https://analytics.superduperai.co/e' }
            $body = '{"events":[{"source":"superduper-dsp","platform":"windows","name":"pack_downloaded","props":{"pack":"salamander-grand-v3","result":"' + $result + '"}}]}'
            try { Invoke-RestMethod -Uri $url -Method Post -ContentType 'application/json' -Body $body -TimeoutSec 3 | Out-Null } catch {}
        }
    }
    Write-Host 'Salamander Grand Piano V3 by Alexander Holm (CC-BY 3.0) https://creativecommons.org/licenses/by/3.0/'
}
