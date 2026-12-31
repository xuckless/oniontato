# Oniontato's installer for Windows (PowerShell 5.1 or newer): the app (`app`), or the server with its dashboard
# (`server`). It installs into your own user folder, without administrator rights, and sends nothing about you anywhere.
#
# Everything is inside one function that the last line calls, so a download that was cut short runs nothing.
function Install-Oniontato {
    $ErrorActionPreference = 'Stop'
    $ProgressPreference = 'SilentlyContinue'

    # Where releases are, and the keys a release must be signed with. A release that changes the keys is signed
    # with the old ones and carries this script with the new ones (docs/releasing.md).
    $releases = 'https://github.com/xuckless/oniontato/releases'
    $sshKey = '@SSH_KEY@'
    $hybridKey = '@HYBRID_KEY@'

    $usage = @'
usage: install.ps1 app|server [--update] [--version X.Y.Z] [--uninstall [--delete-data]]

  app       the Oniontato app
  server    Oniontato Server: the dashboard and the server it runs

  --update        bring what is installed to the newest release
  --version X     install exactly that release, older ones included
  --uninstall     remove it; your data is kept unless you say otherwise
  --delete-data   with --uninstall: remove the data too, without asking
'@
    $name = ''; $action = 'install'; $wanted = ''; $deleteData = $false
    for ($i = 0; $i -lt $args.Count; $i++) {
        switch -CaseSensitive ($args[$i]) {
            { $_ -ceq 'app' -or $_ -ceq 'server' } { $name = $_ }
            '--update' { $action = 'update' }
            '--uninstall' { $action = 'uninstall' }
            '--delete-data' { $deleteData = $true }
            '--version' { $i++; $wanted = [string]$args[$i]; if (-not $wanted) { throw '--version needs a number, such as 1.2.3' } }
            { $_ -ceq '-h' -or $_ -ceq '--help' } { Write-Host $usage; return }
            default { throw "$_ is not understood.`n$usage" }
        }
    }
    if (-not $name) { throw "say what to install.`n$usage" }

    $row = @{
        app    = @{ Title = 'Oniontato'; Id = 'com.oniontato.oniontato'; Program = 'oniontato.exe' }
        server = @{ Title = 'Oniontato Server'; Id = 'com.oniontato.dashboard'; Program = 'oniontato-dashboard.exe' }
    }[$name]
    $title = $row.Title
    $dest = Join-Path $env:LOCALAPPDATA "Programs\Oniontato\$name"
    $dataFolders = @((Join-Path $env:APPDATA $row.Id), (Join-Path $env:LOCALAPPDATA $row.Id))
    $shortcut = Join-Path $env:APPDATA "Microsoft\Windows\Start Menu\Programs\$title.lnk"
    $scheme = 'HKCU:\Software\Classes\oniontato'
    $runKey = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run'
    if ($env:PROCESSOR_ARCHITECTURE -ne 'AMD64') { throw "there is no Oniontato for this processor: $env:PROCESSOR_ARCHITECTURE" }
    $arch = 'x86_64'

    # An install that was stopped between its two renames: the old version goes back.
    if (-not (Test-Path -LiteralPath $dest) -and (Test-Path -LiteralPath "$dest.old")) { [IO.Directory]::Move("$dest.old", $dest) }
    $installed = ''; $installedDate = ''
    if (Test-Path -LiteralPath "$dest\VERSION") {
        $installed, $installedDate = (Get-Content -LiteralPath "$dest\VERSION" -TotalCount 1) -split ' '
    }

    # A program from this folder that is running. Its files are not changed under it.
    function Stop-First {
        $running = Get-Process | Where-Object { $_.Path -and $_.Path.StartsWith("$dest\", [StringComparison]::OrdinalIgnoreCase) }
        if ($running) {
            $how = 'Quit it (from its tray icon, or its menu)'
            if ($name -eq 'server') { $how = 'Quit it from its tray icon, which stops the server cleanly (a server you started by hand: stop it)' }
            throw "$title is running. $how, then run this again. Nothing was changed."
        }
    }

    if ($action -eq 'uninstall') {
        if (-not $installed) {
            Write-Host "$title is not installed here. Nothing was changed."
            if (-not $deleteData) { return }
        }
        Stop-First
        if ($installed) {
            Write-Host "This removes $title $installed from $dest."
            if (Test-Path -LiteralPath $shortcut) { Remove-Item -LiteralPath $shortcut -Force }
            # The link scheme and the start at login, only where they start this copy.
            $command = (Get-ItemProperty -Path "$scheme\shell\open\command" -ErrorAction SilentlyContinue).'(default)'
            if ($command -and $command.Contains("$dest\")) { Remove-Item -Path $scheme -Recurse -Force }
            $start = (Get-ItemProperty -Path $runKey -ErrorAction SilentlyContinue).$title
            if ($start -and $start.Contains("$dest\")) { Remove-ItemProperty -Path $runKey -Name $title }
            Remove-Item -LiteralPath $dest -Recurse -Force
        }
        if (-not $deleteData -and [Environment]::UserInteractive) {
            Write-Host "Your data is in:`n$($dataFolders -join "`n")"
            if ($name -eq 'server') { Write-Host "It is the server itself: every org, account and message kept on it. Deleting it can't be undone." }
            else { Write-Host "It is your accounts and messages on this computer. Deleting it can't be undone." }
            try { $deleteData = (Read-Host 'Type delete to remove it too, or press Enter to keep it') -ceq 'delete' } catch { }
        }
        if ($deleteData) {
            foreach ($folder in $dataFolders) { if (Test-Path -LiteralPath $folder) { Remove-Item -LiteralPath $folder -Recurse -Force } }
            Write-Host "$title and its data are removed."
        } else {
            Write-Host "$title is removed. Your data was kept, in:`n$($dataFolders -join "`n")"
        }
        return
    }

    if (-not $sshKey.StartsWith('ssh-ed25519 ')) { throw 'this copy of the installer has no release key: nothing has been published with it yet.' }
    if (-not (Get-Command ssh-keygen -ErrorAction SilentlyContinue)) {
        throw 'ssh-keygen is needed to check the download and was not found. Add the "OpenSSH Client" in Settings, Optional features, and run this again. Nothing was changed.'
    }
    # Three numbers, compared as numbers.
    function Read-Version($text) {
        if ($text -notmatch '^[0-9]{1,9}\.[0-9]{1,9}\.[0-9]{1,9}$') { return $null }
        [version]$text
    }
    if ($wanted -and -not (Read-Version $wanted)) { throw "$wanted is not a version, such as 1.2.3." }
    if ($action -eq 'update' -and -not $installed) { throw "$title is not installed here, so there is nothing to update." }
    Stop-First

    $from = if ($wanted) { "$releases/download/v$wanted" } else { "$releases/latest/download" }
    [Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12
    function Get-File($url, $to, $problem) {
        try { Invoke-WebRequest -UseBasicParsing -Uri $url -OutFile $to } catch { throw "$problem Nothing was changed." }
    }

    if ($installed) { Write-Host "$title $installed (released $installedDate) is installed." }
    $asked = if ($wanted) { $wanted } else { 'the newest release' }
    Write-Host "Looking for $asked at $releases ..."

    $parent = Split-Path -Parent $dest
    New-Item -ItemType Directory -Force -Path $parent | Out-Null
    $stage = Join-Path $parent ".new.$([IO.Path]::GetRandomFileName())"
    try {
        New-Item -ItemType Directory -Path $stage, "$stage\dl" | Out-Null
        $dl = "$stage\dl"
        $list = "$dl\SHA256SUMS"
        Get-File "$from/SHA256SUMS" $list "could not download the list of files for $asked."
        $claimed = ((Get-Content -LiteralPath $list -TotalCount 1) -split ' ')[1]
        if (-not $wanted -and $installed -and $claimed -ceq $installed) {
            Write-Host "$installed is what the site offers and what you have. Nothing was changed."
            return
        }
        Get-File "$from/SHA256SUMS.sig" "$dl\SHA256SUMS.sig" 'could not download the signature.'
        $unsigned = "is not signed with the key this installer knows. Either somebody changed it, or the key was changed and this installation missed the release that carries the new one: the releases page ($releases) names that release; install it with --version, then update again. Nothing was changed."
        [IO.File]::WriteAllText("$dl\signers", "oniontato $sshKey`n")
        # Start-Process hands the file to ssh-keygen as it is; a PowerShell pipe would rewrite its line ends.
        $check = Start-Process ssh-keygen -NoNewWindow -Wait -PassThru -RedirectStandardInput $list `
            -RedirectStandardOutput "$dl\check.out" -RedirectStandardError "$dl\check.err" `
            -ArgumentList "-Y verify -f `"$dl\signers`" -I oniontato -n oniontato-release -s `"$dl\SHA256SUMS.sig`""
        if ($check.ExitCode -ne 0) { throw "the list of files $unsigned" }

        $lines = @(Get-Content -LiteralPath $list)
        $unreadable = 'the list of files can not be read. Nothing was changed.'
        if ($lines.Count -lt 2 -or $lines[0] -cnotmatch '^oniontato ([0-9.]+) ([0-9]{4}-[0-9]{2}-[0-9]{2})$') { throw $unreadable }
        $version = $Matches[1]; $date = $Matches[2]
        $sums = New-Object 'System.Collections.Generic.Dictionary[string,string]'
        foreach ($line in $lines[1..($lines.Count - 1)]) {
            if ($line -cnotmatch '^([0-9a-f]{64})  ([A-Za-z0-9._-]+)$' -or $Matches[2].Contains('..') -or $Matches[2] -eq '.' -or $sums.ContainsKey($Matches[2])) { throw $unreadable }
            $sums.Add($Matches[2], $Matches[1])
        }
        if (-not (Read-Version $version)) { throw "the list names a version that can't be read. Nothing was changed." }

        # An update is checked a second time, by the program that is already here: Ed25519 and ML-DSA-65.
        if ($installed) {
            $checker = "$dest\oniontato-release.exe"
            if (-not (Test-Path -LiteralPath $checker)) { throw "$checker is missing, so the update can't be checked. Uninstall (your data is kept) and install again." }
            Get-File "$from/SHA256SUMS.hybrid" "$dl\SHA256SUMS.hybrid" 'could not download the second signature.'
            $second = Start-Process -FilePath $checker -NoNewWindow -Wait -PassThru `
                -RedirectStandardOutput "$dl\check.out" -RedirectStandardError "$dl\check.err" `
                -ArgumentList "verify $hybridKey `"$list`" `"$dl\SHA256SUMS.hybrid`""
            if ($second.ExitCode -ne 0) { throw "the list of files $unsigned" }
        }

        $older = $installed -and ([version]$version -lt [version]$installed)
        if ($wanted) {
            if ($version -cne $wanted) { throw "asked for $wanted but was given the list of $version. Nothing was changed." }
            if ($older) { Write-Host "Note: $version is older than $installed. Data a newer version has written may not open in it." }
        } elseif ($older) {
            throw "the site offers $version (released $date), older than the installed $installed. Nothing was changed. To go back on purpose: --version $version"
        }

        $archive = "oniontato-$name-$version-windows-$arch.zip"
        Write-Host "$title $version, released $date. This will:"
        Write-Host "  download $archive and check it against the signed list"
        Write-Host "  put it in $dest"
        Write-Host "  add it to the Start menu$(if ($name -eq 'app') { ', and open oniontato:// links with it' })"

        # The listed file, from this release, byte for byte.
        foreach ($file in $archive, 'install.ps1') {
            if (-not $sums.ContainsKey($file)) { throw "release $version has no ${file}: there is no build for this system. Nothing was changed." }
            Get-File "$releases/download/v$version/$file" "$dl\$file" "the download of $file failed."
            if ((Get-FileHash -Algorithm SHA256 -LiteralPath "$dl\$file").Hash -ne $sums[$file]) {
                throw "$file does not match the signed list: it was cut short or changed. Nothing was changed."
            }
        }
        Expand-Archive -LiteralPath "$dl\$archive" -DestinationPath "$stage\files"
        if (-not (Test-Path -LiteralPath "$stage\files\$($row.Program)") -or -not (Test-Path -LiteralPath "$stage\files\oniontato-release.exe")) {
            throw 'the download does not hold what it should. Nothing was changed.'
        }
        Copy-Item -LiteralPath "$dl\install.ps1" -Destination "$stage\files\install.ps1"
        [IO.File]::WriteAllText("$stage\files\VERSION", "$version $date`n")

        Stop-First
        # Renames only, so that the place holds the old version or the new one.
        if (Test-Path -LiteralPath "$dest.old") { Remove-Item -LiteralPath "$dest.old" -Recurse -Force }
        if (Test-Path -LiteralPath $dest) { [IO.Directory]::Move($dest, "$dest.old") }
        try { [IO.Directory]::Move("$stage\files", $dest) }
        catch {
            if (Test-Path -LiteralPath "$dest.old") { [IO.Directory]::Move("$dest.old", $dest) }
            throw
        }
        if (Test-Path -LiteralPath "$dest.old") { Remove-Item -LiteralPath "$dest.old" -Recurse -Force -ErrorAction SilentlyContinue }
    } finally {
        if (Test-Path -LiteralPath $stage) { Remove-Item -LiteralPath $stage -Recurse -Force -ErrorAction SilentlyContinue }
    }

    # The new version is in place. What follows only tells Windows about it.
    $program = "$dest\$($row.Program)"
    $link = (New-Object -ComObject WScript.Shell).CreateShortcut($shortcut)
    $link.TargetPath = $program
    $link.WorkingDirectory = $env:USERPROFILE
    $link.IconLocation = "$dest\oniontato.ico"
    $link.Save()
    if ($name -eq 'app') {
        # What the app itself registers when it runs, so that a link works before the first start.
        New-Item -Path "$scheme\shell\open\command" -Force | Out-Null
        Set-ItemProperty -Path $scheme -Name '(default)' -Value "URL:$($row.Id) protocol"
        Set-ItemProperty -Path $scheme -Name 'URL Protocol' -Value ''
        Set-ItemProperty -Path "$scheme\shell\open\command" -Name '(default)' -Value "`"$program`" `"%1`""
    }

    Write-Host ''
    Write-Host "$title $version is installed. To start it, open `"$title`" from the Start menu."
    Write-Host "Update:    powershell -ExecutionPolicy Bypass -File `"$dest\install.ps1`" $name --update"
    Write-Host "Uninstall: powershell -ExecutionPolicy Bypass -File `"$dest\install.ps1`" $name --uninstall"
}
Install-Oniontato @args
