using AppWrap.Build;
using AppWrap.Cli;
using AppWrap.Core;

internal static class RecipeScratchChecks
{
    public static async Task RunAsync(string evidence, Action<string, bool> check)
    {
        var root = Path.Combine(evidence, "recipe-scratch-" + Guid.NewGuid().ToString("N")); Directory.CreateDirectory(root);
        var package = Path.Combine(root, "package"); var recipe = Path.Combine(package, BrandingRecipe.RecipeRelativePath); Directory.CreateDirectory(Path.GetDirectoryName(recipe)!); File.WriteAllText(recipe, "{}");
        var backendBase = Path.Combine(root, "base"); var backend = Path.Combine(backendBase, "third_party", "portableapps"); Directory.CreateDirectory(backend);
        var state = Path.Combine(root, "state"); var output = Path.Combine(root, "result.exe");
        var scratch = Path.Combine(Path.GetTempPath(), "awrs-" + Guid.NewGuid().ToString("N")); Directory.CreateDirectory(scratch);
        try
        {
            var parsed = CliArguments.Parse(["recipe", "build", recipe, "--sha256", new string('0', 64), "--output", output, "--scratch", scratch]);
            check("Recipe CLI exposes explicit scratch without importing trust", parsed.Value("scratch") == scratch && !parsed.Has("approve-sources"));
            check("Recipe scratch accepts an explicit separate short local folder", RecipeBuildService.ValidateScratchRoot(backendBase, state, recipe, output, scratch) == scratch);
            foreach (var invalid in new[] { Path.GetPathRoot(root)!, package, backend, Path.Combine(root, "missing"), Path.Combine(root, "output-scratch") })
            {
                var destination = output;
                if (invalid.EndsWith("output-scratch", StringComparison.Ordinal)) { Directory.CreateDirectory(invalid); destination = Path.Combine(invalid, "inside.exe"); }
                var rejected = false; try { RecipeBuildService.ValidateScratchRoot(backendBase, state, recipe, destination, invalid); } catch (UserInputException) { rejected = true; }
                check("Recipe scratch refuses protected/missing/overlapping roots", rejected);
            }
            var refusedHash = false;
            try { await new RecipeBuildService(backendBase, state).ExecuteAsync(recipe, new string('0', 64), output, false, [], scratchRoot: scratch); }
            catch (UserInputException error) { refusedHash = error.Message.Contains("reviewed recipe changed", StringComparison.Ordinal); }
            check("Explicit recipe scratch keeps mandatory hash validation and cleans failed owned child", refusedHash && !Directory.EnumerateFileSystemEntries(scratch).Any() && !File.Exists(output));
            var link = Path.Combine(root, "linked-scratch");
            var junction = await ProcessRunner.RunAsync(Path.Combine(Environment.SystemDirectory, "cmd.exe"), ["/d", "/c", "mklink", "/J", link, scratch], root, default, TimeSpan.FromSeconds(10));
            check("Recipe scratch linked-root fixture created", junction.ExitCode == 0);
            if (junction.ExitCode == 0)
            {
                try
                {
                    var rejected = false; try { RecipeBuildService.ValidateScratchRoot(backendBase, state, recipe, output, link); } catch (UserInputException) { rejected = true; }
                    check("Recipe scratch rejects linked roots without touching target", rejected && !Directory.EnumerateFileSystemEntries(scratch).Any());
                }
                finally { Directory.Delete(link); }
            }
        }
        finally { Directory.Delete(scratch); }
    }
}
