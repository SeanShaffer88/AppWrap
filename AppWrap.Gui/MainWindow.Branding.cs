using System.IO;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Media;
using AppWrap.Build;
using AppWrap.Core;
using AppWrap.Imaging;
using Microsoft.Win32;

namespace AppWrap.Gui;
public partial class MainWindow
{
    private CancellationTokenSource? brandingPreviewCancellation;
    private int brandingPreviewRevision;
    private readonly SemaphoreSlim brandingPreviewGate = new(1, 1);
    private readonly List<Task> brandingPreviewTasks = [];
    private void RenderBranding(StackPanel panel)
    {
        Question.Text = "Application Icon And Installer Artwork";
        Hint.Text = "Same Captured Conversion As Builds · Application/Menu Icon · Optional Independent Setup Icon · Installer Left Pane";
        var grid = new Grid(); grid.ColumnDefinitions.Add(new()); grid.ColumnDefinitions.Add(new() { Width = new GridLength(370) });
        var fields = new StackPanel { Margin = new(0, 0, 20, 0) }; grid.Children.Add(fields);
        void ImageField(string label, string? value, Action<string?> set)
        {
            var draftKey = "Branding:" + label; fields.Children.Add(Label(label)); var row = new Grid(); row.ColumnDefinitions.Add(new()); row.ColumnDefinitions.Add(new() { Width = GridLength.Auto }); row.ColumnDefinitions.Add(new() { Width = GridLength.Auto });
            var box = new TextBox { Text = Authoring.RawFields.TryGetValue(draftKey, out var rawPath) ? rawPath : value ?? "", FontSize = 16, MinHeight = 40, ToolTip = "Optional local image; blank uses the shared default." }; box.TextChanged += (_, _) => { Authoring.RawFields[draftKey] = box.Text; set(string.IsNullOrWhiteSpace(box.Text) ? null : box.Text); }; row.Children.Add(box);
            var choose = SmallButton("Choose…", "Choose" + label); choose.Click += (_, _) => { var picker = new OpenFileDialog { Title = label, Filter = "Pictures|*.png;*.ico;*.bmp;*.jpg;*.jpeg;*.gif;*.tif;*.tiff", CheckFileExists = true }; if (picker.ShowDialog(this) == true) { Authoring.RawFields.Remove(draftKey); set(picker.FileName); Render(); } }; Grid.SetColumn(choose, 1); row.Children.Add(choose);
            var clear = SmallButton("Default", "Clear" + label); clear.Click += (_, _) => { Authoring.RawFields.Remove(draftKey); set(null); Render(); }; Grid.SetColumn(clear, 2); row.Children.Add(clear); fields.Children.Add(row);
        }
        ImageField("Application And Menu Icon (Optional)", icon, value => icon = value);
        ImageField("Setup Executable Icon Override (Optional)", setupIcon, value => setupIcon = value);
        ImageField("Installer Left-Pane Image (Optional)", sidebar, value => sidebar = value);
        fields.Children.Add(Label("Used: Standard Setup and compiled PortableApps artwork. PAF export retains the normalized artwork and an offline AppWrap compile recipe. Stock wizard replaces its own generated artwork; use the retained recipe to reproduce it."));
        var preview = new StackPanel(); Grid.SetColumn(preview, 1); grid.Children.Add(preview);
        var caption = new TextBlock { Text = "Conversion Not Run", FontSize = 16, TextWrapping = TextWrapping.Wrap }; preview.Children.Add(caption);
        var images = new StackPanel { Orientation = Orientation.Horizontal }; var iconColumn = new StackPanel { Margin = new(0, 0, 20, 0) }; var appIcon = new Image { Width = 128, Height = 128, Stretch = Stretch.None }; var setupPreview = new Image { Width = 96, Height = 96, Stretch = Stretch.Uniform }; iconColumn.Children.Add(Label("App Icon")); iconColumn.Children.Add(appIcon); iconColumn.Children.Add(Label("Setup Icon")); iconColumn.Children.Add(setupPreview); var leftPane = new Image { Width = 164, Height = 314, Stretch = Stretch.None }; images.Children.Add(iconColumn); images.Children.Add(leftPane); preview.Children.Add(images);
        var update = SmallButton("Update Converted Preview", "UpdateBrandingPreview"); update.Click += (_, _) => QueueBrandingPreview(appIcon, setupPreview, leftPane, caption); fields.Children.Add(update);
        panel.Children.Add(grid); QueueBrandingPreview(appIcon, setupPreview, leftPane, caption);
    }
    private void QueueBrandingPreview(Image icon, Image setup, Image sidebar, TextBlock caption)
    {
        brandingPreviewTasks.RemoveAll(t => t.IsCompleted);
        brandingPreviewTasks.Add(UpdateBrandingPreviewAsync(icon, setup, sidebar, caption));
    }
    private async Task UpdateBrandingPreviewAsync(Image iconPreview, Image setupPreview, Image sidebarPreview, TextBlock caption)
    {
        brandingPreviewCancellation?.Cancel(); var request = ++brandingPreviewRevision; var cancellationSource = new CancellationTokenSource(); brandingPreviewCancellation = cancellationSource;
        var parent = Path.Combine(StateDirectory, "Previews"); var stage = Path.Combine(parent, Guid.NewGuid().ToString("N"));
        bool entered = false;
        try
        {
            await brandingPreviewGate.WaitAsync(cancellationSource.Token); entered = true;
            InputRules.SafePath(parent); Directory.CreateDirectory(stage); File.WriteAllText(Path.Combine(stage, ".appwrap-preview"), "Owned branding preview");
            caption.Text = "Converting Captured Bytes…";
            var input = OutputInput(OutputMode.Standard, Path.Combine(stage, "unused.exe"));
            var captured = await BrandingAssets.CaptureAsync(input, stage, null, cancellationSource.Token);
            var converted = await ImageAssets.RunOnStaAsync(() => (Icon: ImageAssets.Load(Path.Combine(captured.AssetsDirectory, "appicon_128.png")), Setup: ImageAssets.Load(captured.SetupIconPath), Sidebar: ImageAssets.Load(captured.SidebarPath)), cancellationSource.Token);
            if (request != brandingPreviewRevision) return;
            iconPreview.Source = converted.Icon; setupPreview.Source = converted.Setup; sidebarPreview.Source = converted.Sidebar;
            caption.Text = $"Converted: Icon 128 × 128 · Sidebar 164 × 314 BGR24\nSource: {(captured.Sidebar is { } art ? art.Width + " × " + art.Height : "Composed Default")}\nCaptured Conversion · PE Embedding And Wizard Rendering Not Yet Tested";
        }
        catch (OperationCanceledException) { if (request == brandingPreviewRevision) caption.Text = "Preview Cancelled"; }
        catch (Exception error) { if (request == brandingPreviewRevision) caption.Text = "Image Not Ready: " + error.Message; }
        finally
        {
            if (entered) brandingPreviewGate.Release();
            cancellationSource.Dispose(); if (ReferenceEquals(brandingPreviewCancellation, cancellationSource)) brandingPreviewCancellation = null;
            try { if (Directory.Exists(stage) && InputRules.IsWithin(stage, parent) && File.Exists(Path.Combine(stage, ".appwrap-preview"))) { InputRules.SafePath(stage); Directory.Delete(stage, true); } }
            catch (Exception error) when (error is IOException or UnauthorizedAccessException or UserInputException) { AddActivity("Preview Cleanup Incomplete", stage); caption.ToolTip = "Retained owned preview: " + stage; }
        }
    }
}
