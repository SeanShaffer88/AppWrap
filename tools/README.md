# AppWrap developer tools

Use [the maintained offline verifier](../docs/verification.md) to validate an explicit plan and run its selected, independently reviewed stages. [The inert example](examples/verification-plan.json) contains placeholders and grants no execution authority. `Invoke-AppWrapVerification.ps1` supplies fixed verified arrays and delegates to the existing canonical SDK/GUI/autonomy/recovery tools; it is not a second build system.

`AppWrap.Verification.psm1` contains the original pure DevBuild result selector only. Import starts no work. `Test-AppWrapVerification.ps1` is an explicit original inert planner/receipt fixture runner, not a compiler or runtime portability test. All new source must finish and pass independent review before executable verification.
