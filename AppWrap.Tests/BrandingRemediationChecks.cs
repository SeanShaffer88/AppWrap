using AppWrap.Build;
using AppWrap.Core;
using AppWrap.Imaging;
using AppWrap.Generators;
using System.Security.Cryptography;
using System.Windows.Media;
using System.Windows.Media.Imaging;

/// <summary>Deferred regression source. These checks perform no compiler or installer execution.</summary>
internal static class BrandingRemediationChecks
{
    public static async Task RunAsync(string repositoryRoot, string evidence, Action<string, bool> check)
    {
        var root = Path.Combine(evidence, "branding-remediation-" + Guid.NewGuid().ToString("N")); Directory.CreateDirectory(root);
        var source = Path.Combine(root, "source"); var payload = Path.Combine(root, "payload"); var stage = Path.Combine(root, "stage");
        Directory.CreateDirectory(source); Directory.CreateDirectory(payload); Directory.CreateDirectory(stage);
        var image = Path.Combine(source, "selected.png");
        await ImageAssets.RunOnStaAsync(() =>
        {
            var encoder = new PngBitmapEncoder(); encoder.Frames.Add(BitmapFrame.Create(ImageAssets.DefaultIcon()));
            using var stream = File.Create(image); encoder.Save(stream); return true;
        }, default);
        File.Copy(image, Path.Combine(payload, "selected.png"));
        // An image contained in the source is read from the same already captured payload,
        // even if the original changes before branding capture.
        File.WriteAllText(image, "original changed after payload capture");
        var input = new AppWrapInput(source, "Branding fixture", "1", "fixture.exe", false, false, Path.Combine(root, "result.exe"),
            LauncherIconPath: image, SidebarImagePath: image);
        var branding = await BrandingAssets.CaptureAsync(input, stage, payload, default);
        check("Branding same original is captured once across roles", ReferenceEquals(branding.ApplicationIcon, branding.SetupIcon) && ReferenceEquals(branding.ApplicationIcon, branding.Sidebar));
        check("Branding capture stores original dimensions and normalized reference", branding.ApplicationIcon is { Width: 128, Height: 128, Bytes: > 0 } && branding.ApplicationIcon.OriginalReference == Path.GetFullPath(image));
        var first = branding.ApplyTo(input); var both = branding.ApplyTo(input with { Mode = OutputMode.PortableApps }); var paf = branding.ApplyTo(input with { Mode = OutputMode.PafPackage });
        check("Single Both PAF reuse identical immutable conversions", first.LauncherIconPath == both.LauncherIconPath && both.LauncherIconPath == paf.LauncherIconPath && first.SidebarImagePath == paf.SidebarImagePath);
        var before = File.ReadAllBytes(first.LauncherIconPath!); File.WriteAllText(image, "another change"); branding.Verify();
        check("Original edits cannot change captured icon bytes", before.SequenceEqual(File.ReadAllBytes(both.LauncherIconPath!)));
        var ico = File.ReadAllBytes(first.LauncherIconPath!);
        check("Normalized icon retains all seven ICO frames", ico[0] == 0 && ico[2] == 1 && BitConverter.ToUInt16(ico, 4) == 7);
        var portableIcons = Path.Combine(root, "staged-icons"); BrandingAssets.CopyPortableAssets(first, portableIcons, default);
        foreach (var file in branding.Files.Where(f => f.RelativePath.StartsWith("appicon", StringComparison.Ordinal)))
            check("Portable staging consumes exact captured icon bytes " + file.RelativePath,
                File.ReadAllBytes(Path.Combine(branding.AssetsDirectory, file.RelativePath)).SequenceEqual(File.ReadAllBytes(Path.Combine(portableIcons, file.RelativePath))));
        await ImageAssets.RunOnStaAsync(() =>
        {
            foreach (var size in new[] { 16, 32, 75, 128, 256 })
            {
                var png = ImageAssets.Load(Path.Combine(branding.AssetsDirectory, $"appicon_{size}.png"));
                check("Captured PNG dimensions " + size, png.PixelWidth == size && png.PixelHeight == size);
            }
            var preview = ImageAssets.PreviewSidebar(branding.Sidebar!.CapturedPath);
            var actual = new FormatConvertedBitmap(ImageAssets.Load(first.SidebarImagePath!), PixelFormats.Bgr24, null, 0);
            var left = new byte[164 * 314 * 3]; var right = new byte[left.Length];
            preview.CopyPixels(left, 164 * 3, 0); actual.CopyPixels(right, 164 * 3, 0);
            check("Sidebar frozen preview is actual centered crop pixels", preview.IsFrozen && preview.PixelWidth == 164 && preview.PixelHeight == 314 && preview.Format == PixelFormats.Bgr24 && left.SequenceEqual(right));
            return true;
        }, default);
        var bitmap = File.ReadAllBytes(first.SidebarImagePath!);
        check("Sidebar file is actual 24-bit 164 by314 BMP", bitmap[0] == 'B' && bitmap[1] == 'M' && BitConverter.ToInt32(bitmap, 18) == 164 && Math.Abs(BitConverter.ToInt32(bitmap, 22)) == 314 && BitConverter.ToUInt16(bitmap, 28) == 24);
        using (var cancelled = new CancellationTokenSource())
        {
            cancelled.Cancel(); bool refused = false;
            try { await BrandingAssets.CaptureAsync(input, stage, payload, cancelled.Token); } catch (OperationCanceledException) { refused = true; }
            check("Branding cancellation preserves cancellation result", refused);
        }
        bool repeated = false;
        try { await BrandingAssets.CaptureAsync(input, stage, payload, default); } catch (UserInputException) { repeated = true; }
        check("Second capture cannot silently replace original snapshot", repeated);
        var encodedReceipt = Path.Combine(root, "bounded-receipt.json"); bool sizeRefused = false;
        try { await BrandingReceiptEncoding.WriteAsync(encodedReceipt, new { paths = new[] { new string('\u0800', 1000) } }, default, 1024); }
        catch (UserInputException error) { sizeRefused = OperationCleanup.GetOutcome(error)?.RetainedPaths.Count > 0; }
        check("UTF8 escaped receipt refuses before publication and preserves partial evidence", sizeRefused && !File.Exists(encodedReceipt));
        await RecipeChecks(repositoryRoot, root, first, check);
    }

    private static async Task RecipeChecks(string repositoryRoot, string root, AppWrapInput captured, Action<string, bool> check)
    {
        // Inert backend fixture is sufficient for export/hash refusal; it is NEVER executed.
        var baseDirectory = Path.Combine(root, "fixture-base"); var backend = Path.Combine(baseDirectory, "third_party", "portableapps");
        Directory.CreateDirectory(Path.Combine(backend, "App", "nsis")); Directory.CreateDirectory(Path.Combine(backend, "App", "installer")); Directory.CreateDirectory(Path.Combine(backend, "Other", "Source"));
        File.WriteAllText(Path.Combine(backend, "provenance.json"), "{\"version\":\"3.9.24\",\"archiveSha256\":\"" + BrandingRecipe.ArchiveSha256 + "\"}");
        File.WriteAllText(Path.Combine(backend, "AppWrapPackagingBuilder.exe"), "inert fixture; must never execute");
        File.WriteAllText(Path.Combine(backend, "App", "nsis", "makensis.exe"), "inert fixture; must never execute");
        File.WriteAllText(Path.Combine(backend, "Other", "Source", "License.txt"), "original fixture notice");
        File.Copy(Path.Combine(repositoryRoot, "third_party", "portableapps", "App", "installer", "PortableApps.comInstaller.nsi"),
            Path.Combine(backend, "App", "installer", "PortableApps.comInstaller.nsi"));
        var package = Path.Combine(root, "canonical-package"); Directory.CreateDirectory(Path.Combine(package, "App", "AppInfo"));
        File.Copy(captured.LauncherIconPath!, Path.Combine(package, "App", "AppInfo", "appicon.ico"));
        File.WriteAllText(Path.Combine(package, "App", "AppInfo", "appinfo.ini"), PortableAppsGenerator.Generate(captured));
        File.WriteAllText(Path.Combine(package, "App", "AppInfo", "installer.ini"), "[Version]\nVersion=3.9.24\n");
        var recipe = await BrandingRecipe.ExportAsync(package, captured, baseDirectory, default);
        check("PAF recipe retains actual normalized sidebar", File.ReadAllBytes(Path.Combine(package, BrandingRecipe.BrandingRelativePath, "sidebar.bmp")).SequenceEqual(File.ReadAllBytes(captured.SidebarImagePath!)));
        // Keep this integrity fixture below the real compiler path ceiling, independent of the evidence-root depth.
        var scratch = Path.Combine(Path.GetTempPath(), "awbr-" + Guid.NewGuid().ToString("N")); Directory.CreateDirectory(scratch);
        try
        {
        var hash = Convert.ToHexString(SHA256.HashData(File.ReadAllBytes(recipe))); bool validated = false; bool refused = false;
        File.AppendAllText(Path.Combine(package, BrandingRecipe.BrandingRelativePath, "sidebar.bmp"), "changed");
        try { await BrandingRecipe.CompileAsync(recipe, hash, baseDirectory, scratch, (_, _) => { validated = true; return Task.CompletedTask; }, default); }
        catch (UserInputException error) { refused = error.Message == "The exported package changed. Re-export its offline recipe."; }
        check("Recipe rejects altered asset bytes before any compiler consumer", refused && !validated);
        check("Recipe never mutates installed backend art", !File.Exists(Path.Combine(backend, "App", "installer", "PortableApps.comInstaller.bmp")));
        refused = false;
        try { await BrandingRecipe.CompileAsync(recipe, new string('0', 64), baseDirectory, scratch, (_, _) => Task.CompletedTask, default); }
        catch (UserInputException) { refused = true; }
        check("Recipe requires independently reviewed exact SHA", refused);
        }
        finally { Directory.Delete(scratch, recursive: true); }
    }
}
