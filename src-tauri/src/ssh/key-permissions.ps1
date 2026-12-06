# Windows PowerShell / .NET Framework. Keep the same open file throughout the review.
$ErrorActionPreference = 'Stop'
$stream = $null
try {
    $path = $env:SSHUTTLE_UI_KEY_PATH
    $rights = [System.Security.AccessControl.FileSystemRights]
    $sidType = [System.Security.Principal.SecurityIdentifier]
    $user = [System.Security.Principal.WindowsIdentity]::GetCurrent().User
    $trusted = @($user.Value, 'S-1-5-18', 'S-1-5-32-544',
        'S-1-5-80-956008885-3418522649-1831038044-1853292631-2271478464')
    $canFix = $true
    try {
        $stream = [IO.FileStream]::new($path, [IO.FileMode]::Open,
            ($rights::Read -bor $rights::ChangePermissions), [IO.FileShare]::Read, 4096, [IO.FileOptions]::None)
    } catch [UnauthorizedAccessException] {
        $canFix = $false
        $stream = [IO.File]::OpenRead($path)
    }
    $head = [byte[]]::new(80)
    $count = $stream.Read($head, 0, $head.Length)
    if ([Text.Encoding]::ASCII.GetString($head, 0, $count) -notmatch '^-----BEGIN [A-Z0-9 ]*PRIVATE KEY-----\r?\n') { exit 0 }
    $acl = $stream.GetAccessControl()
    $owner = $acl.GetOwner($sidType).Value
    if ($owner -notin $trusted) {
        throw 'OpenSSH requires a trusted file owner. Check the owner in Properties > Security > Advanced.'
    }
    function Get-UntrustedAllowRules($security) {
        $security.GetAccessRules($true, $true, $sidType) | Where-Object {
            $_.AccessControlType -eq 'Allow' -and $_.IdentityReference.Value -notin $trusted
        }
    }
    if (-not (Get-UntrustedAllowRules $acl)) { exit 0 }
    if (-not $canFix -or $owner -ne $user.Value) {
        throw 'Other accounts have access to this private key. Ask its owner to restrict access in Properties > Security.'
    }
    [Console]::WriteLine('review')
    if ([Console]::ReadLine() -ne 'yes') { exit 0 }

    # Preserve trusted entries and deny rules, including those previously inherited.
    $acl = $stream.GetAccessControl()
    if ($acl.GetOwner($sidType).Value -ne $user.Value) { throw 'The file owner changed. Select the key again.' }
    $acl.SetAccessRuleProtection($true, $true)
    foreach ($rule in (Get-UntrustedAllowRules $acl)) { $acl.RemoveAccessRuleSpecific($rule) }
    $acl.AddAccessRule([System.Security.AccessControl.FileSystemAccessRule]::new($user, $rights::Read, 'Allow'))
    $stream.SetAccessControl($acl)
    if (Get-UntrustedAllowRules ($stream.GetAccessControl())) { throw 'The filesystem did not apply the requested permissions.' }
} catch {
    [Console]::Error.WriteLine($_.Exception.Message)
    exit 1
} finally {
    if ($stream) { $stream.Dispose() }
}
