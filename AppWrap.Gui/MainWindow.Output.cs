using System.IO;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Media;
using AppWrap.Build;
using AppWrap.Core;
using AppWrap.Core.Wizard;
using Microsoft.Win32;

namespace AppWrap.Gui;

public partial class MainWindow
{
    private IReadOnlyList<OutputMode> ActiveTargets => Authoring.Targets.AsReadOnly();
    private bool IsBoth => ActiveTargets.Count > 1;
    private bool IsPaf => ActiveTargets.Count == 1 && ActiveTargets.Contains(OutputMode.PafPackage);
    private bool UsesPortable => ActiveTargets.Any(t => t != OutputMode.Standard);
    private string SelectionKey => IsBoth && ActiveTargets.Count == 2 && UsesStandard && ActiveTargets.Contains(OutputMode.PortableApps) ? "Both"
        : ActiveTargets.Count == 1 ? Mode == OutputMode.PortableApps ? "Portable" : Mode == OutputMode.PafPackage ? "PafPackage" : "Standard"
        : string.Join("+", ActiveTargets.OrderBy(t => t));
    private bool FolderDestination => IsBoth || IsPaf;
    private string PafFolderName => PackageNaming.GetFolderName(name.Trim());
    private string PafDestination => Authoring.OutputPaths.TryGetValue(OutputMode.PafPackage, out var chosen) && !string.IsNullOrWhiteSpace(chosen) ? chosen : Path.Combine(outputFolder, PafFolderName);
    private PackageNamingStyle namingStyle = PackageNamingStyle.NameVersionSetup;
    private string outputFolder = Environment.GetFolderPath(Environment.SpecialFolder.DesktopDirectory);
    private bool destinationChosen;
    private string OutputDraftKey => "OutputLocationDraft:" + SelectionKey;
    private string InvalidOutputDraftKey => "Invalid:OutputLocation:" + SelectionKey;
    private TextBox? outputLocationDisplay;
    private readonly List<(OutputMode Mode, TextBlock Text)> filenamePreviews = [];

    private string GeneratedName(OutputMode mode) => PackageNaming.GetFileName(name.Trim(), version.Trim(), mode, namingStyle);
    private string SingleDestination => string.IsNullOrEmpty(output) ? Path.Combine(outputFolder, GeneratedName(Mode)) : output;
    /// <summary>The destination AppWrap suggested at the last render — the baseline the reconciliation rule compares a chosen destination against.</summary>
    private string suggestedOutput = "";
    private string SuggestedDestination() => Path.Combine(outputFolder, GeneratedName(Mode));
    private string DefaultTargetPath(OutputMode mode, string folder) => Path.Combine(folder, mode == OutputMode.PafPackage ? PafFolderName : GeneratedName(mode));
    private string EffectiveTargetPath(OutputMode mode) => Authoring.OutputPaths.TryGetValue(mode, out var selected) && !string.IsNullOrWhiteSpace(selected) ? selected : DefaultTargetPath(mode, outputFolder);
    private void RelocateGeneratedOutputs(string folder)
    {
        foreach (var mode in ActiveTargets)
        {
            var key = "Workflow.GeneratedOutput." + mode;
            if (!Authoring.OutputPaths.TryGetValue(mode, out var selected) || Authoring.RawFields.TryGetValue(key, out var generated) && WizardPaths.SamePath(selected, generated))
            { Authoring.OutputPaths[mode] = DefaultTargetPath(mode, folder); Authoring.RawFields[key] = Authoring.OutputPaths[mode]; }
        }
        outputFolder = folder;
    }

    /// <summary>
    /// The destination AppWrap would suggest for the current fields, or
    /// null while they cannot produce one. PackageNaming validates for a
    /// finished build: it throws <see cref="UserInputException"/> on a
    /// blank or invalid name or version, and it has no file name at all
    /// for a PAF Package, whose destination is a folder. Mode switches,
    /// name/version edits and renders all run on partially entered state,
    /// so they go through this non-throwing form; the build path keeps
    /// the strict validation. (Calling SuggestedDestination from the
    /// ModeChanged handler made switching to PAF Package throw out of a
    /// radio-button event and close the program.)
    /// </summary>
    private string? TrySuggestedDestination()
    {
        try { return IsPaf ? PafDestination : SuggestedDestination(); }
        catch (UserInputException) { return null; }
    }

    private void InvalidateOutputName()
    {
        // Name, version, mode or filename style changed, so the suggested
        // destination moved. A chosen destination (Save as… or typed) that
        // merely echoes the previous suggestion follows it; a diverged
        // custom path is the user's own text and is left alone, keeping
        // its folder. With no override there is nothing to reconcile.
        // While the fields cannot produce a suggestion yet (a mode switch
        // before a name exists, a name being retyped), there is no new
        // baseline to reconcile against: keep the chosen destination and
        // clear the baseline until a suggestion exists again.
        var next = TrySuggestedDestination();
        if (next is null) { suggestedOutput = ""; return; }
        if (!string.IsNullOrEmpty(output))
        {
            var reconciled = WizardPaths.ReconcileSuggestion(output, suggestedOutput, next);
            output = WizardPaths.SamePath(reconciled, next) ? "" : reconciled;
            var basis = string.IsNullOrEmpty(output) ? next : output;
            if (Path.GetDirectoryName(Path.GetFullPath(basis)) is { Length: > 0 } folder) outputFolder = folder;
        }
        suggestedOutput = next;
        foreach (var mode in ActiveTargets)
        {
            var key = "Workflow.GeneratedOutput." + mode;
            if (Authoring.RawFields.TryGetValue(key, out var previous) && Authoring.OutputPaths.TryGetValue(mode, out var chosen) && WizardPaths.SamePath(previous, chosen))
            {
                try { var generated = DefaultTargetPath(mode, outputFolder); Authoring.OutputPaths[mode] = generated; Authoring.RawFields[key] = generated; if (mode == Mode && !IsPaf) output = generated; }
                catch (UserInputException) { /* Keep the last valid suggestion while the name/version is incomplete. */ }
            }
        }
    }

    /// <summary>
    /// Commits a typed/pasted destination from the output step's editable
    /// box. For folder destinations (Both, PAF Package) the text is the
    /// destination folder; otherwise it is the full package file path.
    /// Relative text resolves against the current output folder. Build
    /// still runs the usual destination validation afterwards.
    /// </summary>
    private void CommitOutputText(string text)
    {
        Authoring.RawFields[OutputDraftKey] = text;
        var typed = WizardPaths.NormalizePathText(text);
        if (typed.Length == 0) { destinationChosen = false; Authoring.RawFields[InvalidOutputDraftKey] = "Choose a package destination."; InvalidateReviewedPlan(); Render(); return; }
        try
        {
            var full = Path.GetFullPath(Path.IsPathRooted(typed) ? typed : Path.Combine(outputFolder, typed));
            if (FolderDestination)
            {
                if (WizardPaths.SamePath(full, outputFolder) && destinationChosen) { Authoring.RawFields.Remove(InvalidOutputDraftKey); Authoring.RawFields.Remove(OutputDraftKey); CommitOutputChoices(); Render(); return; }
                RelocateGeneratedOutputs(full);
            }
            else
            {
                if (WizardPaths.SamePath(full, SingleDestination) && destinationChosen) { Authoring.RawFields.Remove(InvalidOutputDraftKey); Authoring.RawFields.Remove(OutputDraftKey); CommitOutputChoices(); Render(); return; }
                output = full;
                Authoring.OutputPaths[Mode] = full; Authoring.RawFields.Remove("Workflow.GeneratedOutput." + Mode);
                if (Path.GetDirectoryName(full) is { Length: > 0 } folder) outputFolder = folder;
            }
            destinationChosen = true; Authoring.RawFields.Remove(InvalidOutputDraftKey); Authoring.RawFields.Remove(OutputDraftKey); CommitOutputChoices();
            Render();
        }
        catch (Exception ex) when (ex is ArgumentException or NotSupportedException or PathTooLongException)
        {
            Authoring.RawFields[InvalidOutputDraftKey] = ex.Message;
            ShowError(new UserInputException("That location is not a valid path. Check it and try again."));
        }
    }

    private void RenderOutput(StackPanel panel)
    {
        filenamePreviews.Clear();
        Question.Text = IsBoth ? "Where should we save the outputs?" : IsPaf ? "Where should the portable app folder be created?" : Mode == OutputMode.Standard ? "Where should the installer be saved?" : "Where should the portable package be saved?";
        Hint.Text = IsBoth ? "Outputs: " + WorkflowStart.Summary(Authoring) + ". Custom paths are retained; choosing a shared folder relocates generated defaults only." : IsPaf ? "Creates a portable app folder with its root launcher, development files and offline package recipe. Test its behavior separately." : "Choose a filename style and location, then review the complete plan before building.";
        if (!IsPaf)
        {
            var namingRow = new Grid { Margin = new(0, 0, 0, 8) };
            namingRow.ColumnDefinitions.Add(new() { Width = GridLength.Auto }); namingRow.ColumnDefinitions.Add(new());
            var namingLabel = Label("Filename style"); namingLabel.Margin = new(0, 0, 14, 0); namingLabel.VerticalAlignment = VerticalAlignment.Center;
            namingRow.Children.Add(namingLabel);
            var styles = Identify(new ComboBox { ItemsSource = PackageNaming.Labels, SelectedIndex = (int)namingStyle, FontSize = 16, MinHeight = 38, Height = 40 }, "NamingStyle");
            styles.SelectionChanged += (_, _) => { if (styles.SelectedIndex < 0) return; namingStyle = (PackageNamingStyle)styles.SelectedIndex; InvalidateOutputName(); UpdateOutputPreview(); };
            Grid.SetColumn(styles, 1); namingRow.Children.Add(styles); panel.Children.Add(namingRow);
        }
        var location = new Grid(); location.ColumnDefinitions.Add(new()); location.ColumnDefinitions.Add(new() { Width = GridLength.Auto });
        var value = Authoring.RawFields.TryGetValue(OutputDraftKey, out var locationDraft) ? locationDraft : FolderDestination ? outputFolder : SingleDestination;
        suggestedOutput = TrySuggestedDestination() ?? "";
        var path = Identify(new TextBox { Text = value, ToolTip = "Type or paste a path, or use the button to browse", Style = null, BorderThickness = new(0), Background = Brushes.Transparent, FontFamily = MonoFont, IsReadOnly = false, Padding = new(0, 6, 8, 6), FontSize = 16, VerticalContentAlignment = VerticalAlignment.Center }, FolderDestination ? "OutputFolder" : "OutputPath");
        path.SetResourceReference(Control.ForegroundProperty, "Text"); location.Children.Add(path);
        WirePathCommit(path, CommitOutputText);
        outputLocationDisplay = path;
        var choose = Identify(new Button { Content = FolderDestination ? "Choose folder…" : "Save as…", Padding = new(12, 6, 12, 6), MinHeight = 40, FontSize = 16 }, FolderDestination ? "BrowseOutputFolder" : "BrowseOutputPath");
        choose.Click += (_, _) => BrowseOutput(); Grid.SetColumn(choose, 1); location.Children.Add(choose);
        var locationCard = new Border { Child = location, CornerRadius = new(4), Padding = new(10, 4, 4, 4), BorderThickness = new(1), Margin = new(0, 0, 0, 8) };
        locationCard.SetResourceReference(Border.BackgroundProperty, "InputSurface"); locationCard.SetResourceReference(Border.BorderBrushProperty, "Border"); panel.Children.Add(locationCard);
        foreach (var mode in ActiveTargets) FilenamePreview(panel, mode == OutputMode.Standard ? "Setup" : mode == OutputMode.PortableApps ? "Installer" : "Folder", EffectiveTargetPath(mode), mode);
        var editPaths = SmallButton("Edit Each Output Path…", "EditTargetOutputs"); editPaths.Click += (_, _) => EditTargetOutputPaths(); panel.Children.Add(editPaths);
    }

    private void UpdateOutputPreview()
    {
        if (outputLocationDisplay != null) { outputLocationDisplay.Text = FolderDestination ? outputFolder : SingleDestination; outputLocationDisplay.ToolTip = "Type or paste a path, or use the button to browse"; }
        suggestedOutput = TrySuggestedDestination() ?? "";
        foreach (var preview in filenamePreviews) { preview.Text.Text = EffectiveTargetPath(preview.Mode); preview.Text.ToolTip = preview.Text.Text; }
    }
    private void EditTargetOutputPaths()
    {
        var dialog = new Window { Owner = this, Title = "Exact Output Paths", Width = Math.Min(950, SystemParameters.WorkArea.Width), Height = Math.Min(380, SystemParameters.WorkArea.Height), Background = Background, Foreground = Foreground, FontSize = 18, ResizeMode = ResizeMode.NoResize, WindowStartupLocation = WindowStartupLocation.CenterOwner };
        var panel = new StackPanel { Margin = new(20) }; var selected = ActiveTargets.FirstOrDefault();
        var targets = Identify(new ComboBox { ItemsSource = ActiveTargets.Select(mode => new { Mode = mode, Label = WorkflowStart.TargetLabel(mode) }).ToArray(), DisplayMemberPath = "Label", SelectedValuePath = "Mode", SelectedValue = selected, FontSize = 18, MinHeight = 40 }, "ExactOutputTarget"); panel.Children.Add(targets);
        var path = Identify(new TextBox { Text = EffectiveTargetPath(selected), FontSize = 18, MinHeight = 42, Margin = new(0, 10, 0, 10) }, "ExactOutputPath"); panel.Children.Add(path);
        var status = new TextBlock { FontSize = 16, MaxHeight = 48, TextWrapping = TextWrapping.Wrap, TextTrimming = TextTrimming.CharacterEllipsis }; panel.Children.Add(status);
        var loading = false;
        void LoadPath() { loading = true; try { path.Text = Authoring.RawFields.TryGetValue("Workflow.OutputDraft." + selected, out var draft) ? draft : EffectiveTargetPath(selected); } finally { loading = false; } }
        targets.SelectionChanged += (_, _) => { if (targets.SelectedValue is OutputMode mode) { selected = mode; status.Text = ""; LoadPath(); } };
        path.TextChanged += (_, _) => { if (!loading) { Authoring.RawFields["Workflow.OutputDraft." + selected] = path.Text; InvalidateReviewedPlan(); } };
        var apply = SmallButton("Apply Exact Path", "ApplyTargetOutputPath"); apply.Click += (_, _) =>
        {
            try { var full = Path.GetFullPath(path.Text); InputRules.SafePath(full); Authoring.OutputPaths[selected] = full; Authoring.RawFields.Remove("Workflow.GeneratedOutput." + selected); Authoring.RawFields.Remove("Workflow.OutputDraft." + selected); RestoreOutputForTarget(); destinationChosen = true; InvalidateReviewedPlan(); status.Text = "Exact path applied. Build Plan will validate this destination."; }
            catch (Exception error) { status.Text = error.Message; ShowError(error); }
        }; panel.Children.Add(apply);
        var done = SmallButton("Done — Drafts Kept", "TargetOutputsDone"); done.Click += (_, _) => dialog.Close(); panel.Children.Add(done); dialog.Closed += (_, _) => Render(); dialog.Content = panel; StyleOwnedWindow(dialog); LoadPath(); dialog.ShowDialog();
    }

    private void FilenamePreview(StackPanel panel, string label, string value, OutputMode mode)
    {
        var row = new Grid { Margin = new(0, 1, 0, 1) }; row.ColumnDefinitions.Add(new() { Width = new GridLength(76) }); row.ColumnDefinitions.Add(new());
        var caption = Label(label); caption.FontSize = 16; caption.Margin = new(0); row.Children.Add(caption);
        var preview = new TextBlock { Text = value, ToolTip = value, FontSize = 16, TextWrapping = TextWrapping.NoWrap, TextTrimming = TextTrimming.CharacterEllipsis };
        filenamePreviews.Add((mode, preview));
        Grid.SetColumn(preview, 1); row.Children.Add(preview); panel.Children.Add(row);
    }

    private AppWrapInput OutputInput(OutputMode mode, string path) => new(source, name, version, executable, startMenu, desktop, path, mode,
        icon, sidebar, Authoring.StandardOptions, mode == OutputMode.Standard ? null : profileState.EffectiveProfile,
        Authoring.SourceKind, projectSession?.Documents.Select(d => new AppWrap.Core.Projects.ProjectDocumentDraft(d.Id, d.RelativePath, d.Language, d.Text)).ToArray(), Authoring.StandardSetup, Authoring.ScratchRoot,
        null, setupIcon, Authoring.LaunchKind, Authoring.PackageKind);

    private async Task<bool> BuildSelectionAsync()
    {
        if (!destinationChosen) throw new UserInputException("Choose a location for your finished package first.");
        await ReviewPlanAsync(); return false;
    }
}
