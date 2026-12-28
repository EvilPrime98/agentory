<#
.SYNOPSIS
    Download Microsoft's ConPTY (conpty.dll and OpenConsole.exe) into a folder.

.DESCRIPTION
    Takes a pinned version of the Microsoft.Windows.Console.ConPTY package from nuget.org, checks
    its hash and the signatures of the two x64 files, and puts them side by side: conpty.dll looks
    for OpenConsole.exe next to itself. The app ships them in `conpty\` beside the exe for
    Windows 10.

    To update, change $Version and $Sha256 together.

.PARAMETER OutputDirectory
    Folder that receives the two files. Created if missing.

.EXAMPLE
    scripts\fetch-conpty.ps1 -OutputDirectory target\debug\conpty
#>
[CmdletBinding()]
param(
    [Parameter(Mandatory = $true)]
    [string]$OutputDirectory
)

$ErrorActionPreference = 'Stop'
# The progress bar of Windows PowerShell 5.1 slows downloads to a crawl.
$ProgressPreference = 'SilentlyContinue'
# Started from a shell that PowerShell 7 started, 5.1 inherits a module path that hides its own
# modules, so load them from its own folder.
foreach ($module in 'Microsoft.PowerShell.Utility', 'Microsoft.PowerShell.Security', 'Microsoft.PowerShell.Archive') {
    Import-Module (Join-Path $PSHOME "Modules\$module")
}
[Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12

$Version = '1.25.261218001'
$Sha256  = '86e2d70f26646b6d717471d31d3c66651de9c2d96fd3e893a798e1682c9054ed'
$Package = 'microsoft.windows.console.conpty'
$Url     = "https://api.nuget.org/v3-flatcontainer/$Package/$Version/$Package.$Version.nupkg"

$temp = Join-Path ([IO.Path]::GetTempPath()) ('agentory-conpty-' + [Guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Path $temp | Out-Null
try {
    # Expand-Archive in 5.1 only accepts the .zip extension.
    $zip = Join-Path $temp 'conpty.zip'
    Invoke-WebRequest -Uri $Url -OutFile $zip -UseBasicParsing
    $actual = (Get-FileHash -Path $zip -Algorithm SHA256).Hash
    if ($actual -ne $Sha256) { throw "SHA-256 of $Url is $actual, expected $Sha256" }

    $unpacked = Join-Path $temp 'package'
    Expand-Archive -Path $zip -DestinationPath $unpacked
    $files = @(
        (Join-Path $unpacked 'runtimes\win-x64\native\conpty.dll'),
        (Join-Path $unpacked 'build\native\runtimes\x64\OpenConsole.exe')
    )
    foreach ($file in $files) {
        $signature = Get-AuthenticodeSignature -FilePath $file
        if ($signature.Status -ne 'Valid' -or
            $signature.SignerCertificate.Subject -notmatch '(^|, )O=Microsoft Corporation(,|$)') {
            throw "$file is not signed by Microsoft Corporation ($($signature.Status))"
        }
    }

    New-Item -ItemType Directory -Path $OutputDirectory -Force | Out-Null
    Copy-Item -Path $files -Destination $OutputDirectory -Force
    Write-Host "==> ConPTY $Version in $OutputDirectory"
} finally {
    Remove-Item $temp -Recurse -Force
}
