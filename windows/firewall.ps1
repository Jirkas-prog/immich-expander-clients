param(
    [ValidateSet('status','open','close')][string]$Operation,
    [string]$Program,
    [ipaddress]$Peer,
    [ipaddress]$Endpoint,
    [ValidateRange(1024,65535)][int]$Port
)
# Invoked by the desktop client with its installed executable and saved endpoint.
$ErrorActionPreference = 'Stop'
Import-Module (Join-Path $PSHOME 'Modules/NetSecurity/NetSecurity.psd1') -ErrorAction Stop
if ([IO.Path]::GetFileName($Program) -ine 'VideoTunnel.exe' -or
    ![IO.Path]::IsPathRooted($Program) -or !(Test-Path -LiteralPath $Program -PathType Leaf)) { exit 20 }
function privateAddress([ipaddress]$ip) {
    if(!$ip -or $ip.AddressFamily -ne 'InterNetwork'){return $false}
    $b=$ip.GetAddressBytes()
    $b[0] -eq 10 -or ($b[0] -eq 172 -and $b[1] -ge 16 -and $b[1] -le 31) -or
        ($b[0] -eq 192 -and $b[1] -eq 168) -or ($b[0] -eq 100 -and $b[1] -ge 64 -and $b[1] -le 127)
}
if ($Operation -eq 'open' -and (!(privateAddress $Peer) -or !(privateAddress $Endpoint) -or $Peer.Equals($Endpoint))) { exit 20 }
$pathHash = [Security.Cryptography.SHA256]::Create()
try { $hash = $pathHash.ComputeHash([Text.Encoding]::UTF8.GetBytes($Program.ToLowerInvariant())) }
finally { $pathHash.Dispose() }
$prefix = 'ImmichExpander-' + [BitConverter]::ToString($hash,0,8).Replace('-','') + '-'
$store = 'PersistentStore'
$allow = $prefix+'Pi'
$sources = $prefix+'OtherSources'
$destinations = $prefix+'OtherDestinations'
$base = @{PolicyStore=$store; Program=$Program; Direction='Inbound'; Protocol='TCP'; Profile='Private'}
function rule($name) { Get-NetFirewallRule -PolicyStore $store -Name $name -ErrorAction SilentlyContinue }
function createRule($name,$label,$properties) {
    New-NetFirewallRule @base @properties -Name $name -DisplayName ('Immich Expander - '+$label) | Out-Null
}
function numberAddress([ipaddress]$ip) {
    $bytes=$ip.GetAddressBytes()
    [array]::Reverse($bytes)
    [BitConverter]::ToUInt32($bytes,0)
}
function dotted([uint32]$integer) {
    $bytes=[BitConverter]::GetBytes($integer)
    [array]::Reverse($bytes)
    ([ipaddress]::new($bytes)).IPAddressToString
}
function exceptAddress([ipaddress]$ip) {
    # Disjoint CIDRs cover IPv4 except the selected host. Windows disallows /0.
    $number=[int64](numberAddress $ip)
    for($bit=0;$bit -lt 32;$bit++){
        $size=([int64]1 -shl $bit)
        $other=($number -bxor $size) -band (-$size)
        if($bit -eq 0){dotted $other}else{(dotted $other)+'/'+(32-$bit)}
    }
}
function otherPorts([int]$p) {
    '1-'+($p-1)
    if ($p -lt 65535) { if($p -eq 65534){'65535'}else{([string]($p+1))+'-65535'} }
}
function samePorts($a,$b) { (@($a|Sort-Object) -join ',') -eq (@($b|Sort-Object) -join ',') }
function Remove-EncoderRule($name) {
    if(rule $name){Remove-NetFirewallRule -Name $name -PolicyStore $store}
}
$owned=rule $allow
$savedPort=$Port
if($owned){$savedPort=[int](($owned|Get-NetFirewallPortFilter).LocalPort)}
$deny=$prefix+'Closed-'+$savedPort
$closed=rule $deny
$matchesScope=$false
if($owned){
    $addr=$owned|Get-NetFirewallAddressFilter
    $matchesScope=($addr.RemoteAddress -eq $Peer.IPAddressToString -and $addr.LocalAddress -eq $Endpoint.IPAddressToString -and $savedPort -eq $Port)
}
if($Operation -eq 'status'){
    if($closed -and $owned){exit 5}
    if($closed){exit 2}
    if(!$owned){exit 3}
    if(!$matchesScope){exit 4}
    if($owned.Enabled -ne 'True' -or $owned.Action -ne 'Allow'){exit 5}
    foreach($name in @($sources,$destinations)){
        $guard=rule $name
        if(!$guard -or $guard.Enabled -ne 'True' -or $guard.Action -ne 'Block'){exit 5}
    }
    if($owned.Description -match '^restore:(\{[a-fA-F0-9-]{36}\})$'){
        $original=rule $Matches[1]
        if(!$original -or !(samePorts ($original|Get-NetFirewallPortFilter).LocalPort (otherPorts $savedPort))){exit 5}
    }
    exit 0
}
if($Operation -eq 'close'){
    if(!$owned -and $closed){exit 0}
    if(!$owned){$savedPort=$Port}
    # Close first so the port remains blocked even if recovery is interrupted.
    if(!$closed){createRule $deny 'port closed' @{Action='Block';LocalPort=$savedPort}}
    if($owned -and $owned.Description -match '^restore:(\{[a-fA-F0-9-]{36}\})$'){
        $original=rule $Matches[1]
        if($original -and ($original|Get-NetFirewallApplicationFilter).Program -eq $Program -and
           (samePorts ($original|Get-NetFirewallPortFilter).LocalPort (otherPorts $savedPort))){
            $original|Set-NetFirewallRule -Protocol TCP -LocalPort Any
        }
    }
    Remove-EncoderRule $sources
    Remove-EncoderRule $destinations
    Remove-EncoderRule $allow
    exit 0
}
if($owned){
    if(!$matchesScope -or $closed){exit 4}
    exit 0
}
$block=@(Get-NetFirewallApplicationFilter -Program $Program -PolicyStore $store -ErrorAction SilentlyContinue | Get-NetFirewallRule |
    Where-Object { $_.Direction -eq 'Inbound' -and $_.Action -eq 'Block' -and $_.Enabled -eq 'True' -and
        $_.Profile -eq 'Private' -and $_.DisplayName -ieq 'VideoTunnel.exe' -and $_.Name -match '^\{[a-fA-F0-9-]{36}\}$' } |
    Where-Object {
        $pf=$_|Get-NetFirewallPortFilter
        $af=$_|Get-NetFirewallAddressFilter
        $pf.Protocol -eq 'TCP' -and $pf.LocalPort -eq 'Any' -and $af.RemoteAddress -eq 'Any' -and $af.LocalAddress -eq 'Any'
    })
if($block.Count -gt 1){exit 21}
$originalChanged=$false
$created=[Collections.Generic.List[string]]::new()
$phase=30
try {
    # Limit access to the selected pair even on PCs with a prior broad allow.
    $outside=@(exceptAddress $Peer) + @('::/1','8000::/1')
    createRule $sources 'other sources blocked' @{Action='Block';LocalPort=$Port;RemoteAddress=$outside}
    $created.Add($sources)
    $phase=31
    createRule $destinations 'other destinations blocked' @{Action='Block';LocalPort=$Port;RemoteAddress=$Peer.IPAddressToString;LocalAddress=@(exceptAddress $Endpoint)}
    $created.Add($destinations)
    $phase=32
    $desc=if($block.Count){'restore:'+$block[0].Name}else{'Paired Raspberry Pi'}
    createRule $allow 'paired Raspberry Pi' @{Action='Allow';LocalPort=$Port;LocalAddress=$Endpoint.IPAddressToString;RemoteAddress=$Peer.IPAddressToString;Description=$desc}
    $created.Add($allow)
    $phase=33
    if($block.Count){
        $block[0]|Set-NetFirewallRule -Protocol TCP -LocalPort @(otherPorts $Port)
        $originalChanged=$true
    }
    if($closed){Remove-EncoderRule $deny}
    exit 0
}catch{
    if($originalChanged){$block[0]|Set-NetFirewallRule -Protocol TCP -LocalPort Any}
    foreach($name in $created){Remove-EncoderRule $name}
    [Console]::Error.WriteLine($_.Exception.Message)
    exit $phase
}
