# The CodeView link check of the install smoke (ci.yml windows job, T-101 #200 D2), dot-sourced by
# the smoke and by its failure-branch step (T-228), so both get the verdict from this one file.
# The symbols zip keeps target/release/voicen.exe. The bundler patches that exe in place with the
# bundle type (its log: "Patching ... with bundle type information: nsis"), so the shipped bytes
# differ and are not compared (T-183, T-101 r1#4: that the patch is the only difference is not
# checked). The same link is proved by the GUID and age of the CodeView record (RSDS, then 20
# bytes, then the PDB name) and by the file length, since a frame's offset can be mapped only with
# the same layout. Not exactly one record: red.

function Get-CodeViewLink([string]$path) {
  $bytes = [IO.File]::ReadAllBytes((Resolve-Path -LiteralPath $path).Path)
  $text = [Text.Encoding]::GetEncoding(28591).GetString($bytes)
  $name = "voicen.pdb$([char]0)"
  $records = @()
  for ($at = $text.IndexOf('RSDS', [StringComparison]::Ordinal); $at -ge 0; $at = $text.IndexOf('RSDS', $at + 1, [StringComparison]::Ordinal)) {
    if ($at + 24 + $name.Length -le $text.Length -and [string]::CompareOrdinal($text, $at + 24, $name, 0, $name.Length) -eq 0) { $records += $at }
  }
  if ($records.Count -ne 1) { throw "$path holds $($records.Count) CodeView records naming voicen.pdb, exactly one is required" }
  [pscustomobject]@{ Id = [BitConverter]::ToString($bytes, $records[0] + 4, 20).Replace('-', ''); Length = $bytes.Length }
}

# Assert-CodeViewLink <built> <installed>: throws unless both files hold exactly one CodeView record
# naming voicen.pdb with the same GUID and age, and have the same length; otherwise writes one line.
function Assert-CodeViewLink([string]$built, [string]$installed) {
  $builtLink = Get-CodeViewLink $built
  $installedLink = Get-CodeViewLink $installed
  if ($installedLink.Id -cne $builtLink.Id) { throw "the installed $installed (CodeView GUID and age $($installedLink.Id)) is not the link of $built ($($builtLink.Id))" }
  if ($installedLink.Length -ne $builtLink.Length) { throw "the installed $installed is $($installedLink.Length) bytes, $built $($builtLink.Length) bytes: same link, another layout, so a frame's offset cannot be mapped" }
  Write-Output "$installed is the link of ${built}: CodeView GUID and age $($builtLink.Id), length $($installedLink.Length) and $($builtLink.Length) bytes"
}
