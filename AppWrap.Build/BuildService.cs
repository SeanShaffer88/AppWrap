using AppWrap.Core;
using AppWrap.Core.PortableProfiles;
using AppWrap.Core.Projects;
using AppWrap.Generators;

namespace AppWrap.Build;

public sealed record BuildResult(string OutputPath, string Sha256, long Bytes, string? CleanupWarning = null, string? BuildRecordPath = null);

public sealed partial class BuildService(string baseDirectory, string stateDirectory)
{
    public Task<BuildResult> BuildAsync(AppWrapInput input, CancellationToken cancellationToken) => BuildAsync(input, cancellationToken, null);

    public async Task<BuildResult> BuildAsync(AppWrapInput input, CancellationToken cancellationToken, OutputIdentity? expectedOutput)
    {
        var result = await new BuildPlanningService(baseDirectory, stateDirectory).CreatePlanAsync(BuildPlanningService.SnapshotFromInputs(input), cancellationToken).ConfigureAwait(false);
        if (!result.CanBuild) throw new UserInputException(string.Join("\n", result.Diagnostics.Select(d => d.Message)));
        if (expectedOutput != null)
        {
            if (!BuildPlanningService.Same(expectedOutput.Path, input.OutputPath)) throw new UserInputException("The destination changed; review it again.");
            expectedOutput.Verify();
        }
        var completed = await ExecutePlanAsync(result.Plan!, expectedOutput?.Exists == true ? [input.OutputPath] : [], cancellationToken).ConfigureAwait(false);
        return completed[0];
    }

    private async Task<string> PrepareAsync(AppWrapInput input, string payload, string stage, CancellationToken cancellationToken)
    {
        try
        {
            var output = Path.Combine(stage, "output");
            Directory.CreateDirectory(output);
            string compiled;
            if (input.Mode == OutputMode.Standard)
            {
                var compiler = Path.Combine(baseDirectory, "third_party", "innosetup", "ISCC.exe");
                if (!File.Exists(compiler)) throw new BuildFailureException("A packaging component is missing. Download a complete copy of AppWrap and try again.", "Missing bundled compiler: " + compiler);
                var script = Path.Combine(stage, "package.iss");
                var sourceMap = new List<AppWrap.Core.BuildPlanning.SourceLineOrigin>();
                await File.WriteAllTextAsync(script, InnoSetupGenerator.Generate(input, payload, output, sourceMap), new System.Text.UTF8Encoding(true), cancellationToken).ConfigureAwait(false);
                var sourceDocuments = input.AuthoredDocuments ?? [];
                CompilerFailureEvidence.Register(stage, script, script, sourceMap, input.StandardSetup != null && AppWrap.Core.BuildPlanning.StandardSetupSourcePolicy.HasContent(input.StandardSetup)
                    ? sourceDocuments.Append(AppWrap.Core.BuildPlanning.StandardSetupSourcePolicy.ComposeSource(input)) : sourceDocuments);
                CompilerInvocationEvidence.DeclareFiles(new[] { (script, "EffectiveStandardSetup") }.Concat(new[] { input.LauncherIconPath, input.SetupIconPath, input.SidebarImagePath }.Where(p => p != null).Select(p => (p!, "CapturedBrandingResource"))));
                var result = await ProcessRunner.RunAsync(compiler, ["--quiet", "--no-ide-signtools", "--no-signing", script], stage, cancellationToken, environment: BuildProcessEnvironment.ForInno(stage)).ConfigureAwait(false);
                if (result.ExitCode != 0) throw new BuildFailureException("AppWrap couldn’t build the installer. Try closing running copies of the app, check the app folder, and build again.", $"Compiler exit code: {result.ExitCode}\n{result.Log}");
                compiled = Path.Combine(output, "package.exe");
            }
            else if (input.Mode == OutputMode.PafPackage) compiled = await PortableBuild.BuildPafPackageAsync(input, payload, stage, baseDirectory, cancellationToken).ConfigureAwait(false);
            else compiled = await PortableBuild.BuildAsync(input, payload, stage, baseDirectory, cancellationToken).ConfigureAwait(false);
            cancellationToken.ThrowIfCancellationRequested();
            if (input.Mode == OutputMode.PafPackage)
            {
                if (!Directory.Exists(compiled)) throw new BuildFailureException("The packaging engine did not produce a package. Try again.", "Expected output folder missing: " + compiled);
            }
            else if (!File.Exists(compiled) || new FileInfo(compiled).Length < 2) throw new BuildFailureException("The packaging engine did not produce a package. Try again.", "Expected output missing: " + compiled);
            return compiled;
        }
        catch (BuildFailureException error) { CompilerFailureEvidence.Preserve(stateDirectory, stage, error); throw; }
    }

    internal static void Snapshot(string source, string destination, CancellationToken token)
    {
        long bytes = 0; int entries = 0;
        Copy(source, destination, 0);
        void Copy(string from, string to, int depth)
        {
            if (depth > 40) throw new UserInputException("This app has too many nested folders.");
            InputRules.SafePath(from); Directory.CreateDirectory(to);
            foreach (var entry in Directory.EnumerateFileSystemEntries(from))
            {
                token.ThrowIfCancellationRequested();
                InputRules.SafePath(entry);
                // The AppWrap project file at the source root is tooling state, not
                // payload: it records the source snapshot hash and build history and
                // must never be swept into a package. Only the root file is excluded;
                // nested files with the same name remain ordinary payload.
                if (depth == 0 && !Directory.Exists(entry) && ProjectStore.IsProjectFileName(Path.GetFileName(entry))) continue;
                if (++entries > 50000) throw new UserInputException("Choose a smaller app folder (up to 50,000 files and folders).");
                var target = Path.Combine(to, Path.GetFileName(entry));
                if (Directory.Exists(entry)) Copy(entry, target, depth + 1);
                else
                {
                    bytes += new FileInfo(entry).Length;
                    if (bytes > 20L * 1024 * 1024 * 1024) throw new UserInputException("Choose an app folder smaller than 20 GB.");
                    using var reader = new FileStream(entry, FileMode.Open, FileAccess.Read, FileShare.Read);
                    using var writer = new FileStream(target, FileMode.CreateNew, FileAccess.Write, FileShare.None);
                    var buffer = new byte[81920]; int count;
                    while ((count = reader.Read(buffer)) != 0) { token.ThrowIfCancellationRequested(); writer.Write(buffer, 0, count); }
                }
            }
        }
    }

    private static bool TryDeleteFile(string file) { try { InputRules.SafePath(file); File.Delete(file); return true; } catch (IOException) { return false; } catch (UnauthorizedAccessException) { return false; } catch (UserInputException) { return false; } }
    private static bool TryDeleteStage(string stage, string root)
    {
        try
        {
            if (!InputRules.IsWithin(stage, root)) return false;
            InputRules.SafePath(stage);
            if (Directory.Exists(stage)) Directory.Delete(stage, recursive: true);
            return true;
        }
        catch (IOException) { return false; } catch (UnauthorizedAccessException) { return false; } catch (UserInputException) { return false; }
    }
}
