using AppWrap.Build;

/// <summary>Deferred native ABI checks; invoke only after implementation and native rebuild gates.</summary>
internal static class UpgradeGuardAbiChecks
{
    public static async Task RunAsync(string repositoryRoot, string evidence, Action<string, bool> check)
    {
        var executable = Path.Combine(repositoryRoot, "native", "UpgradeGuard", "AppWrap.UpgradeGuard.exe");
        var root = Path.Combine(evidence, "guard-abi-" + Guid.NewGuid().ToString("N")); Directory.CreateDirectory(root);
        var launcher = "AbsentLauncher" + Guid.NewGuid().ToString("N") + ".exe";
        async Task Case(string label, string[] arguments, int expected)
        {
            var result = await ProcessRunner.RunAsync(executable, arguments, root, default, TimeSpan.FromSeconds(15));
            check(label, result.ExitCode == expected);
        }
        await Case("Native preflight-only validates root without process closure", [root, "", "", "preflight-only"], 0);
        await Case("Native preflight-only refuses process targets", [root, launcher, "app.exe", "preflight-only"], 2);
        await Case("Native guard preserves prior App Payload ABI", [root, launcher, "bin\\AbsentPayload.exe"], 0);
        await Case("Native guard accepts exact root-relative ABI", [root, launcher, "App\\Example\\AbsentPayload.exe", "root-relative"], 0);
        await Case("Native guard accepts all exact declared executable variants", [root, launcher, "App\\Example\\AbsentPayload.exe", "root-relative-list", "App\\Example64\\AbsentPayload.exe", "App\\Parameterized\\AbsentPayload.exe"], 0);
        await Case("Native guard deduplicates exact variant identities", [root, launcher, "App\\Example\\AbsentPayload.exe", "root-relative-list", "app\\example\\absentpayload.EXE"], 0);
        await Case("Native guard validates every variant before process action", [root, launcher, "App\\Example\\AbsentPayload.exe", "root-relative-list", "..\\outside.exe"], 2);
        await Case("Native guard refuses non executable variant", [root, launcher, "App\\Example\\AbsentPayload.exe", "root-relative-list", "App\\payload.dll"], 2);
        await Case("Native guard refuses rooted extra variant", [root, launcher, "App\\Example\\AbsentPayload.exe", "root-relative-list", "C:\\outside.exe"], 2);
        await Case("Native guard bounds declared executable variants", new[] { root, launcher, "App\\First.exe", "root-relative-list" }.Concat(Enumerable.Range(1, 16).Select(i => "App\\Variant" + i + ".exe")).ToArray(), 2);
        await Case("Native guard refuses unknown mode", [root, launcher, "App\\Example\\AbsentPayload.exe", "other"], 2);
        await Case("Native guard refuses case-altered mode", [root, launcher, "App\\Example\\AbsentPayload.exe", "ROOT-RELATIVE"], 2);
        await Case("Native guard refuses excess arguments", [root, launcher, "App\\Example\\AbsentPayload.exe", "root-relative", "extra"], 2);
        await Case("Native guard refuses root traversal", [root, launcher, "..\\AbsentPayload.exe", "root-relative"], 2);
        await Case("Native guard refuses root-relative non executable", [root, launcher, "App\\Example\\payload.dll", "root-relative"], 2);
        await Case("Native guard refuses rooted payload", [root, launcher, "C:\\AbsentPayload.exe", "root-relative"], 2);
        await Case("Native guard refuses path alias", [root, launcher, "App\\.\\AbsentPayload.exe", "root-relative"], 2);
        var outside = Path.Combine(evidence, "guard-outside-" + Guid.NewGuid().ToString("N")); Directory.CreateDirectory(outside);
        var marker = Path.Combine(outside, "untouched.txt"); File.WriteAllText(marker, "outside destination marker");
        var app = Path.Combine(root, "App"); Directory.CreateDirectory(app); var link = Path.Combine(app, "resources");
        var junction = await ProcessRunner.RunAsync(Path.Combine(Environment.SystemDirectory, "cmd.exe"), ["/d", "/c", "mklink", "/J", link, outside], root, default, TimeSpan.FromSeconds(10));
        check("Native destination junction fixture created", junction.ExitCode == 0);
        if (junction.ExitCode == 0)
        {
            try
            {
                await Case("Native preflight-only refuses unrelated descendant junction", [root, "", "", "preflight-only"], 2);
                await Case("Native raw ABI refuses unrelated descendant junction", [root, launcher, "AbsentPayload.exe"], 2);
                await Case("Native root-relative ABI refuses unrelated descendant junction", [root, launcher, "App\\AbsentPayload.exe", "root-relative"], 2);
                await Case("Native variant ABI refuses unrelated descendant junction", [root, launcher, "App\\AbsentPayload.exe", "root-relative-list", "App\\Other.exe"], 2);
                check("Native destination checks never modify linked outside marker", File.ReadAllText(marker) == "outside destination marker");
            }
            finally { Directory.Delete(link); }
        }
    }
}
