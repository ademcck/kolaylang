# Installs Kolay on Windows, or moves it to the newest version:
#   irm https://kolaylang.com/install.ps1 | iex
# It runs the same installer that the download page offers, without its windows. It needs no administrator.
# $env:KOLAY_VERSION = "0.9.0" takes a certain version. To remove Kolay again: kolay uninstall

# Everything is in a block, so that nothing runs if only a part of this file arrived, and no setting stays behind.
& {
    $ErrorActionPreference = "Stop"
    # Windows PowerShell 5 downloads many times slower while it draws its progress bar.
    $ProgressPreference = "SilentlyContinue"
    [Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12
    if (-not [Environment]::Is64BitOperatingSystem) { throw "Kolay needs a 64-bit Windows" }

    $from = if ($env:KOLAY_RELEASES) { $env:KOLAY_RELEASES } else { "https://github.com/ademcck/kolaylang/releases" }
    $from = if ($env:KOLAY_VERSION) { "$from/download/v$($env:KOLAY_VERSION -replace '^v')" } else { "$from/latest/download" }
    $file = "kolay-windows-x64-setup.exe"
    $tmp = Join-Path ([IO.Path]::GetTempPath()) "kolay-$([Guid]::NewGuid())"
    New-Item -ItemType Directory $tmp | Out-Null
    try {
        Write-Host "downloading $file"
        Invoke-WebRequest "$from/checksums.txt" -OutFile "$tmp\checksums.txt" -UseBasicParsing
        Invoke-WebRequest "$from/$file" -OutFile "$tmp\$file" -UseBasicParsing
        $want = Get-Content "$tmp\checksums.txt" | Where-Object { $_ -match "^(\w{64}) [ *]$([regex]::Escape($file))$" } | ForEach-Object { $Matches[1] }
        $stream = [IO.File]::OpenRead("$tmp\$file")
        try { $got = [BitConverter]::ToString([Security.Cryptography.SHA256]::Create().ComputeHash($stream)) -replace "-" } finally { $stream.Dispose() }
        if (-not $want -or $got -ne $want) { throw "$file is not what was published. Try again, the download may have been damaged" }

        $run = Start-Process "$tmp\$file" "/VERYSILENT", "/SUPPRESSMSGBOXES", "/NORESTART" -Wait -PassThru
        if ($run.ExitCode -ne 0) { throw "the installer stopped with code $($run.ExitCode)" }
    } finally { Remove-Item $tmp -Recurse -Force -ErrorAction SilentlyContinue }

    $dir = (Get-ItemProperty "HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\{7C0B1D0E-5B0C-4C59-9C0E-3F6B8A2D41E7}_is1").InstallLocation.TrimEnd("\")
    # So that it works in this terminal too
    if (($env:Path -split ";") -notcontains $dir) { $env:Path = "$dir;$env:Path" }
    Write-Host "installed $(& "$dir\kolay.exe" --version) in $dir"
    Write-Host "to start, write: kolay new hello"
}
