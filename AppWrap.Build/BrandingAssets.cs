using AppWrap.Core;
using AppWrap.Imaging;
using System.Collections.ObjectModel;
using System.Security.Cryptography;
using System.Runtime.InteropServices;
using System.Text;
using Microsoft.Win32.SafeHandles;

namespace AppWrap.Build;

/// <summary>An immutable identity of bytes captured from one original image selection.</summary>
public sealed record CapturedImage(string OriginalReference, string CapturedPath, string Sha256, long Bytes, int Width, int Height);
public sealed record BrandingFile(string RelativePath, string Sha256, long Bytes);

/// <summary>One build's immutable branding. Original paths are evidence only and are never reopened.</summary>
public sealed class CapturedBranding
{
    public CapturedImage? ApplicationIcon { get; }
    public CapturedImage? SetupIcon { get; }
    public CapturedImage? Sidebar { get; }
    public string AssetsDirectory { get; }
    public string ApplicationIconPath => Path.Combine(AssetsDirectory, "appicon.ico");
    public string SetupIconPath => Path.Combine(AssetsDirectory, "setup.ico");
    public string SidebarPath => Path.Combine(AssetsDirectory, "sidebar.bmp");
    public IReadOnlyList<BrandingFile> Files { get; }
    internal CapturedBranding(CapturedImage? application, CapturedImage? setup, CapturedImage? sidebar, string directory)
    {
        ApplicationIcon = application; SetupIcon = setup; Sidebar = sidebar; AssetsDirectory = directory;
        Files = new ReadOnlyCollection<BrandingFile>(Directory.GetFiles(directory).Order(StringComparer.Ordinal).Select(p =>
            new BrandingFile(Path.GetFileName(p), BrandingAssets.Hash(p), new FileInfo(p).Length)).ToArray());
    }
    public AppWrapInput ApplyTo(AppWrapInput input)
    {
        Verify();
        return input with { LauncherIconPath = ApplicationIconPath, SetupIconPath = SetupIconPath, SidebarImagePath = SidebarPath };
    }
    public void Verify()
    {
        foreach (var file in Files)
        {
            var path = Path.Combine(AssetsDirectory, file.RelativePath); InputRules.SafePath(path);
            if (!File.Exists(path) || new FileInfo(path).Length != file.Bytes || BrandingAssets.Hash(path) != file.Sha256)
                throw new UserInputException("Captured branding changed. Review the images and build again.");
        }
    }
}

public static class BrandingAssets
{
    public const long MaximumImageBytes = 32 * 1024 * 1024;
    /// <summary>Copies the already normalized family byte-for-byte; no second resize changes the previewed pixels.</summary>
    public static void CopyPortableAssets(AppWrapInput capturedInput, string destination, CancellationToken token)
    {
        var icon = capturedInput.LauncherIconPath ?? throw new UserInputException("Capture branding before staging portable assets.");
        var assets = Path.GetDirectoryName(Path.GetFullPath(icon))!;
        if (Path.GetFileName(icon) != "appicon.ico" || !File.Exists(Path.Combine(Path.GetDirectoryName(assets)!, ".appwrap-branding")))
            throw new UserInputException("Portable assets must come from this build's owned branding capture.");
        InputRules.SafePath(destination); Directory.CreateDirectory(destination);
        foreach (var name in new[] { "appicon.ico", "appicon_16.png", "appicon_32.png", "appicon_75.png", "appicon_128.png", "appicon_256.png" })
        {
            token.ThrowIfCancellationRequested(); var from = Path.Combine(assets, name); InputRules.SafePath(from);
            var expected = Hash(from, token); var to = Path.Combine(destination, name); InputRules.SafePath(to);
            File.Copy(from, to, overwrite: true);
            if (Hash(to, token) != expected) throw new IOException("A captured branding asset changed during staging.");
        }
    }
    /// <summary>Caller supplies a unique owned stage. Every distinct original is read once; source-contained images use the captured payload.</summary>
    public static async Task<CapturedBranding> CaptureAsync(AppWrapInput input, string ownedStage, string? capturedPayload, CancellationToken token)
    {
        token.ThrowIfCancellationRequested(); InputRules.SafePath(ownedStage);
        if (!Directory.Exists(ownedStage)) throw new UserInputException("The owned build workspace is missing.");
        var root = Path.Combine(Path.GetFullPath(ownedStage), "branding");
        if (Directory.Exists(root) || File.Exists(root)) throw new UserInputException("Branding has already been captured for this workspace.");
        Directory.CreateDirectory(root);
        await File.WriteAllTextAsync(Path.Combine(root, ".appwrap-branding"), "AppWrap captured branding v1", token).ConfigureAwait(false);
        var originals = Path.Combine(root, "originals"); Directory.CreateDirectory(originals);
        var assets = Path.Combine(root, "assets"); Directory.CreateDirectory(assets);
        var captures = new Dictionary<string, CapturedImage>(StringComparer.OrdinalIgnoreCase);
        async Task<CapturedImage?> Capture(string? selected)
        {
            if (string.IsNullOrWhiteSpace(selected)) return null;
            token.ThrowIfCancellationRequested(); InputRules.SafePath(selected);
            var original = Path.GetFullPath(selected);
            if (captures.TryGetValue(original, out var prior)) return prior;
            var source = capturedPayload != null && InputRules.IsWithin(original, input.SourceFolder)
                ? Path.Combine(capturedPayload, Path.GetRelativePath(input.SourceFolder, original)) : original;
            InputRules.SafePath(source);
            var target = Path.Combine(originals, captures.Count.ToString(System.Globalization.CultureInfo.InvariantCulture) + ".image");
            long copied = 0;
            await using (var reader = new FileStream(source, FileMode.Open, FileAccess.Read, FileShare.Read, 81920, true))
            await using (var writer = new FileStream(target, FileMode.CreateNew, FileAccess.Write, FileShare.None, 81920, true))
            {
                VerifyOpenedFile(reader, source);
                if (reader.Length > MaximumImageBytes) throw new UserInputException("Choose an image smaller than 32 MB.");
                var buffer = new byte[81920]; int count;
                while ((count = await reader.ReadAsync(buffer, token).ConfigureAwait(false)) != 0)
                {
                    copied += count;
                    if (copied > MaximumImageBytes) throw new UserInputException("Choose an image smaller than 32 MB.");
                    await writer.WriteAsync(buffer.AsMemory(0, count), token).ConfigureAwait(false);
                }
            }
            token.ThrowIfCancellationRequested(); var image = await ImageAssets.RunOnStaAsync(() => ImageAssets.Load(target), token).ConfigureAwait(false);
            var capture = new CapturedImage(original, target, Hash(target), copied, image.PixelWidth, image.PixelHeight);
            captures.Add(original, capture); return capture;
        }
        var icon = await Capture(input.LauncherIconPath).ConfigureAwait(false);
        var setup = await Capture(input.SetupIconPath ?? input.LauncherIconPath).ConfigureAwait(false);
        var sidebar = await Capture(input.SidebarImagePath).ConfigureAwait(false);
        token.ThrowIfCancellationRequested();
        return await ImageAssets.RunOnStaAsync(() =>
        {
        ImageAssets.WriteIcons(icon?.CapturedPath, assets);
        if (setup == icon) File.Copy(Path.Combine(assets, "appicon.ico"), Path.Combine(assets, "setup.ico"));
        else
        {
            var setupDirectory = Path.Combine(root, "setup"); ImageAssets.WriteIcons(setup?.CapturedPath, setupDirectory);
            File.Copy(Path.Combine(setupDirectory, "appicon.ico"), Path.Combine(assets, "setup.ico"));
        }
        if (sidebar != null) ImageAssets.WriteSidebar(sidebar.CapturedPath, Path.Combine(assets, "sidebar.bmp"));
        else ImageAssets.WriteSplash(icon?.CapturedPath, input.AppName, Path.Combine(assets, "sidebar.bmp"));
        token.ThrowIfCancellationRequested(); return new CapturedBranding(icon, setup, sidebar, assets);
        }, token).ConfigureAwait(false);
    }
    internal static void VerifyOpenedFile(FileStream file, string expectedPath)
    {
        var buffer = new StringBuilder(32768);
        var count = GetFinalPathNameByHandleW(file.SafeFileHandle, buffer, (uint)buffer.Capacity, 0);
        if (count == 0 || count >= buffer.Capacity) throw new IOException("Could not establish the captured file's local identity.");
        var actual = buffer.ToString();
        if (actual.StartsWith(@"\\?\", StringComparison.Ordinal)) actual = actual[4..];
        if (!string.Equals(actual, Path.GetFullPath(expectedPath), StringComparison.OrdinalIgnoreCase))
            throw new UserInputException("The selected file resolves through a link or alias. Choose its regular local file path.");
        InputRules.SafePath(expectedPath);
    }
    [DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
    private static extern uint GetFinalPathNameByHandleW(SafeFileHandle handle, StringBuilder path, uint length, uint flags);

    internal static string Hash(string path, CancellationToken token = default)
    {
        using var stream = new FileStream(path, FileMode.Open, FileAccess.Read, FileShare.Read);
        VerifyOpenedFile(stream, path);
        using var hash = IncrementalHash.CreateHash(HashAlgorithmName.SHA256);
        var buffer = new byte[81920]; long total = 0; int count;
        while ((count = stream.Read(buffer)) != 0)
        {
            token.ThrowIfCancellationRequested(); total += count;
            if (total > 20L * 1024 * 1024 * 1024) throw new UserInputException("A build input exceeds the safe hashing limit.");
            hash.AppendData(buffer, 0, count);
        }
        return Convert.ToHexString(hash.GetHashAndReset());
    }
}
