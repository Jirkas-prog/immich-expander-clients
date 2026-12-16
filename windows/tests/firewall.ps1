# Run with Windows PowerShell. All firewall operations use the in-memory rules below.
$ErrorActionPreference = 'Stop'
$implementation = Join-Path (Split-Path $PSScriptRoot) 'firewall.ps1'
$testProgram = Join-Path $PSScriptRoot 'VideoTunnel.exe'
$rules = @{}
$peerAddress = '10.20.30.40'
$localAddress = '10.20.30.50'
$legacy = '{11111111-2222-3333-4444-555555555555}'

function Import-Module($Name, $ErrorAction) {
    if ([IO.Path]::GetFileName($Name) -ne 'NetSecurity.psd1') { throw 'Unexpected module' }
}
function Test-Path($LiteralPath, $PathType) { $LiteralPath -eq $testProgram }
function Get-NetFirewallRule {
    param($Name, $PolicyStore, [Parameter(ValueFromPipeline)]$InputObject)
    process {
        if ($Name) { $rules[$Name] }
        elseif ($InputObject) { $InputObject }
    }
}
function Get-NetFirewallApplicationFilter {
    param($Program, $PolicyStore, [Parameter(ValueFromPipeline)]$InputObject)
    process {
        if ($InputObject) { $InputObject }
        else { $rules.Values | Where-Object { $_.Program -eq $Program } }
    }
}
function Get-NetFirewallAddressFilter {
    param([Parameter(ValueFromPipeline)]$InputObject)
    process { $InputObject }
}
function Get-NetFirewallPortFilter {
    param([Parameter(ValueFromPipeline)]$InputObject)
    process { $InputObject }
}
function New-NetFirewallRule {
    param($Name,$DisplayName,$Program,$PolicyStore,$Direction,$Protocol,$Profile,$Action,
          $LocalPort,$LocalAddress='Any',$RemoteAddress='Any',$Description)
    if ($rules.ContainsKey($Name)) { throw 'Duplicate rule' }
    $rules[$Name] = [pscustomobject]@{
        Name=$Name; DisplayName=$DisplayName; Program=$Program; Direction=$Direction
        Protocol=$Protocol; Profile=$Profile; Action=$Action; Enabled='True'
        LocalPort=$LocalPort; LocalAddress=$LocalAddress; RemoteAddress=$RemoteAddress
        Description=$Description
    }
}
function Set-NetFirewallRule {
    param($Protocol,$LocalPort,[Parameter(ValueFromPipeline)]$InputObject)
    process { $InputObject.LocalPort = $LocalPort }
}
function Remove-NetFirewallRule($Name,$PolicyStore) { $rules.Remove($Name) }
function check($condition,$message) { if (!$condition) { throw $message } }
function expect($operation,$code,$peer=$peerAddress,$port=5050) {
    & $implementation -Operation $operation -Program $testProgram -Peer $peer -Endpoint $localAddress -Port $port
    check ($LASTEXITCODE -eq $code) "$operation returned $LASTEXITCODE, expected $code"
}
foreach ($withLegacy in @($true,$false)) {
    $rules.Clear()
    if ($withLegacy) {
        New-NetFirewallRule -Name $legacy -DisplayName 'VideoTunnel.exe' -Program $testProgram -Direction Inbound -Protocol TCP -Profile Private -Action Block -LocalPort Any
    }
    expect status 3
    expect open 0
    expect open 0
    expect status 0
    expect status 4 '10.20.30.41'
    $permitted = @($rules.Values | Where-Object Action -eq Allow)
    check ($permitted.Count -eq 1 -and $permitted[0].RemoteAddress -eq $peerAddress -and $permitted[0].LocalAddress -eq $localAddress -and $permitted[0].LocalPort -eq 5050) 'Wrong allow scope'
    $guard = $rules.Values | Where-Object Name -like '*OtherSources'
    check ($guard.RemoteAddress.Count -eq 34) 'Expected 32 IPv4 ranges plus two IPv6 ranges'
    $guard.Enabled = 'False'
    expect status 5
    $guard.Enabled = 'True'
    if ($withLegacy) { check (($rules[$legacy].LocalPort -join ',') -eq '1-5049,5051-65535') 'Unrelated ports must stay blocked' }
    expect close 0
    expect close 0
    expect status 2
    if ($withLegacy) { check ($rules[$legacy].LocalPort -eq 'Any') 'Original block must return on close' }
    expect open 0
    expect status 0
    expect open 20 '8.8.8.8'
    expect status 0
}
Write-Output 'Firewall open, close, reopen, scope and legacy restoration passed.'
