#Requires -Version 7.4
# Read and extract the MSI with the already installed/cached WiX tool. Never run msiexec.
param(
    [Parameter(Mandatory)] [string] $Msi,
    [Parameter(Mandatory)] [string] $StagedBridge,
    [string] $DarkExe = (Join-Path $env:LOCALAPPDATA 'tauri/WixTools314/dark.exe')
)

$ErrorActionPreference = 'Stop'
$msiPath = (Get-Item -LiteralPath $Msi).FullName
$stagedPath = (Get-Item -LiteralPath $StagedBridge).FullName
$dark = (Get-Item -LiteralPath $DarkExe).FullName
$tempRoot = (Resolve-Path -LiteralPath ([IO.Path]::GetTempPath())).ProviderPath.TrimEnd('\')
$scratch = [IO.Directory]::CreateTempSubdirectory('slate-msi-inspect-').FullName
try {
    $wxs = Join-Path $scratch 'package.wxs'
    $extracted = Join-Path $scratch 'extracted'
    & $dark -nologo -sui -x $extracted -o $wxs $msiPath
    if ($LASTEXITCODE -ne 0) { throw "WiX dark failed ($LASTEXITCODE)" }

    [xml] $xml = Get-Content -LiteralPath $wxs -Raw
    $ns = [Xml.XmlNamespaceManager]::new($xml.NameTable)
    $ns.AddNamespace('w', 'http://schemas.microsoft.com/wix/2006/wi')
    $installDir = $xml.SelectSingleNode('//w:Directory[@Id="INSTALLDIR"]', $ns)
    if (!$installDir -or !$installDir.SelectSingleNode('w:Component/w:File[@Name="device-console-app.exe"]', $ns)) {
        throw 'Desktop EXE is not in INSTALLDIR'
    }
    $bridge = $installDir.SelectSingleNode('w:Component[@Id="SlateMcpBridge"]/w:File[@Id="SlateMcpBridgeExe" and @Name="device-console-mcp-bridge.exe"]', $ns)
    if (!$bridge) { throw 'MCP bridge EXE is not in INSTALLDIR next to the desktop EXE' }
    $feature = '//w:Feature[@Id="External" and (not(@Level) or @Level="1") and @Absent="disallow"]/w:ComponentRef[@Id="SlateMcpBridge"]'
    if (!$xml.SelectSingleNode($feature, $ns)) { throw 'MCP bridge is not in the default, required MSI feature' }

    $bundled = Join-Path $extracted 'File/SlateMcpBridgeExe'
    $hash = (Get-FileHash -LiteralPath $bundled -Algorithm SHA256).Hash
    if ($hash -ne (Get-FileHash -LiteralPath $stagedPath -Algorithm SHA256).Hash) {
        throw 'MSI bridge payload does not match the staged release build'
    }
    Write-Output "Verified: INSTALLDIR/device-console-mcp-bridge.exe; payload SHA-256 $hash"
} finally {
    $resolved = (Resolve-Path -LiteralPath $scratch).ProviderPath
    if (![IO.Path]::GetDirectoryName($resolved).Equals($tempRoot, [StringComparison]::OrdinalIgnoreCase)) {
        throw "Unexpected temporary directory: $resolved"
    }
    Remove-Item -LiteralPath $resolved -Recurse -Force
}
