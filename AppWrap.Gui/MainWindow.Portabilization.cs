using System.Collections.Immutable;
using System.Globalization;
using System.IO;
using System.Text.Json;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Media;
using AppWrap.Build.Audit;
using AppWrap.Core;
using AppWrap.Core.Audit;
using AppWrap.Core.Projects;
using Microsoft.Win32;

namespace AppWrap.Gui;

public partial class MainWindow
{
    private bool portabilizationLegacyAudit, portabilizationOptionsOpen;
    private int portabilizationOptionsPage;
    private long portabilizationRevision;
    private PortabilizationPlan? portabilizationPlan;
    private PortabilizationResult? portabilizationResult;
    private PortabilizationResult? portabilizationPreviousResult;
    private string? portabilizationContinuationDestination, portabilizationContinuationSourceSha256;
    private bool portabilizationContinuationActive;
    private PortabilizationProgress? portabilizationProgress;
    private string? portabilizationError;
    private Func<IPortabilizationService>? portabilizationServiceFactory = null;
    private const string PortabilizationDraftPrefix = "Portabilization.";

    private string PortabilizationDraft(string key, string fallback = "") => key == "Destination" && portabilizationContinuationActive && portabilizationContinuationDestination != null ? portabilizationContinuationDestination : Authoring.RawFields.TryGetValue(PortabilizationDraftPrefix + key, out var value) ? value : fallback;
    private void SetPortabilizationDraft(string key, string value)
    {
        if (PortabilizationDraft(key) == value) return;
        if (key == "Source") { portabilizationContinuationActive = false; portabilizationContinuationSourceSha256 = null; }
        if (key == "Destination" && portabilizationContinuationActive) portabilizationContinuationDestination = value;
        else Authoring.RawFields[PortabilizationDraftPrefix + key] = value;
        portabilizationRevision++; portabilizationPlan = null; portabilizationResult = null; portabilizationError = null; RefreshTaskDeskInspector();
    }

    private void RenderPortabilizationPanel(StackPanel panel)
    {
        Steps.Visibility = Visibility.Collapsed;
        HeaderBar.Visibility = QuestionBlock.Visibility = Visibility.Visible;
        StepLabel.Text = "AUTOMATIC PORTABLE APP"; StepTopic.Text = "";
        BackButton.Visibility = Visibility.Collapsed;
        NextButton.Visibility = Visibility.Visible; NextButton.IsDefault = true;
        NextButton.Content = auditBusy ? "Working…" : portabilizationResult?.Artifacts.Any(a => a.Kind == "PortableFolder") == true ? "Open Portable Folder" : portabilizationResult?.Artifacts.Length > 0 ? "Open Output Folder" : portabilizationResult?.PayloadFolder != null ? "Open Captured Folder" : "Create Portable App";
        NextButton.IsEnabled = !auditBusy;
        bool needsLaunch = portabilizationResult?.Decisions.Any(d => d.Code == "LaunchChoiceRequired" && d.Choices.Length > 0) == true;
        if (needsLaunch) { NextButton.Content = "Continue With Selected App"; NextButton.IsEnabled = portabilizationResult!.Decisions.SelectMany(d => d.Choices).Contains(PortabilizationDraft("Launch")); }
        Question.Text = auditBusy ? "Creating your portable app" : portabilizationResult != null ? "Portable app · " + portabilizationResult.Stage : "Create a portable app";
        Hint.Text = "Selected input runs only in owned isolated boxes. No host fallback, downloads or new driver installation.";
        if (portabilizationError != null) Error.Text = portabilizationError;
        if (auditBusy) { RenderPortabilizationProgress(panel); return; }
        if (portabilizationResult != null) { RenderPortabilizationResult(panel); return; }
        if (portabilizationOptionsOpen && Authoring.Complexity == ComplexityMode.Advanced) { RenderPortabilizationOptions(panel); return; }
        RenderAutomaticTaskDesk(panel);
    }

    private static Grid PortabilizationColumns(StackPanel panel, out StackPanel left, out StackPanel right)
    {
        var columns = new Grid(); columns.ColumnDefinitions.Add(new()); columns.ColumnDefinitions.Add(new() { Width = new GridLength(20) }); columns.ColumnDefinitions.Add(new());
        left = new(); right = new(); Grid.SetColumn(right, 2); columns.Children.Add(left); columns.Children.Add(right); panel.Children.Add(columns); return columns;
    }
    private TextBlock PortabilizationText(string text, string id, double maximumHeight = 50)
    {
        var block = Identify(new TextBlock { Text = text, FontSize = 18, TextWrapping = TextWrapping.Wrap, MaxHeight = maximumHeight, TextTrimming = TextTrimming.CharacterEllipsis, Margin = new(0, 2, 0, 2) }, id);
        block.SetResourceReference(TextBlock.ForegroundProperty, "Text"); return block;
    }
    private void PortabilizationAction(Panel panel, string title, string id, Action action)
    {
        var button = Identify(new Button { Content = title, FontSize = 18, Padding = new(9, 4, 9, 4), MinHeight = 34, Margin = new(0, 0, 7, 0) }, id);
        button.Click += (_, _) => action(); panel.Children.Add(button);
    }
    private void PortabilizationPath(StackPanel panel, string label, string key, string id, bool destination)
    {
        panel.Children.Add(PortabilizationText(label, id + "Label", 26));
        var row = new Grid { Margin = new(0, 0, 0, 5) }; row.ColumnDefinitions.Add(new()); row.ColumnDefinitions.Add(new() { Width = GridLength.Auto });
        var input = Identify(new TextBox { Text = PortabilizationDraft(key), FontSize = 18, MinHeight = 36, Padding = new(6, 3, 6, 3), Margin = new(0, 0, 7, 0) }, id);
        input.TextChanged += (_, _) => SetPortabilizationDraft(key, input.Text); row.Children.Add(input);
        var browse = Identify(new Button { Content = destination ? "Choose…" : "Browse…", FontSize = 18, Padding = new(8, 3, 8, 3), MinHeight = 36 }, id + "Browse");
        browse.Click += (_, _) =>
        {
            if (destination)
            {
                var dialog = new SaveFileDialog { Title = "Choose a new portable app folder name", FileName = "ApplicationPortable", CheckFileExists = false, CheckPathExists = true, OverwritePrompt = false };
                if (dialog.ShowDialog(this) == true) { SetPortabilizationDraft(key, dialog.FileName); Render(); }
            }
            else
            {
                var dialog = new OpenFileDialog { Title = "Choose setup, MSI or archive", Filter = "Installers and archives|*.exe;*.msi;*.zip;*.7z|All files|*.*", CheckFileExists = true };
                if (dialog.ShowDialog(this) == true) { SetPortabilizationDraft(key, dialog.FileName); Render(); }
            }
        };
        Grid.SetColumn(browse, 1); row.Children.Add(browse); panel.Children.Add(row);
    }

    private void UseManualPortabilization()
    {
        if (auditBusy) return;
        auditPanelOpen = false; portabilizationLegacyAudit = false; showingHome = false; idePage = "Guided"; step = 0; Render();
    }
    private void RenderPortabilizationProgress(StackPanel panel)
    {
        DeskStepHeader.Visibility = Visibility.Collapsed;
        RenderPortabilizationStages(panel);
        PortabilizationColumns(panel, out var left, out var right);
        left.Children.Add(PortabilizationText(portabilizationProgress?.Message ?? "Preparing the declared plan…", "PortabilizationProgressMessage", 58));
        left.Children.Add(Identify(new ProgressBar { Height = 8, Minimum = 0, Maximum = 100, Value = Math.Clamp(portabilizationProgress?.Percent ?? 0, 0, 100), IsIndeterminate = portabilizationProgress?.Percent == null, Margin = new(0, 8, 0, 10) }, "PortabilizationProgress"));
        left.Children.Add(PortabilizationText("Stage: " + (portabilizationProgress?.Stage ?? PortabilizationStage.Planned), "PortabilizationStage", 28));
        left.Children.Add(PortabilizationText("Cancel stops only owned work and preserves reported recovery evidence.", "PortabilizationCancelScope", 60));
        right.Children.Add(PortabilizationText("Observation and validation are separate", "PortabilizationCoverageTitle", 50));
        right.Children.Add(PortabilizationText("Only the declared exercise and captured app-specific leaves can be evaluated. Other features and writes may remain unobserved.", "PortabilizationCoverageLimit", 110));
    }
    private void RenderPortabilizationResult(StackPanel panel)
    {
        var result = portabilizationResult!;
        DeskStepHeader.Visibility = Visibility.Collapsed;
        if (RenderResultLaunchChoice(panel)) return;
        RenderPortabilizationStages(panel);
        if (result.Coverage.Any(item => item.Scope == "UnmappedRuntimeWrites" && item.State == PortabilizationCoverageState.Incomplete))
        {
            var notice = Identify(new StackPanel { Margin = new(0, 4, 0, 8) }, "PortabilizationReviewNotice");
            var title = PortabilizationText(result.Artifacts.Length > 0 ? "Package created — review required." : "Review required", "PortabilizationReviewTitle", 30);
            title.FontWeight = FontWeights.SemiBold; title.TextTrimming = TextTrimming.None;
            var explanation = PortabilizationText("Automatic checks found changes outside declared app state. Review coverage before relying on this package.", "PortabilizationReviewExplanation", 56);
            explanation.TextTrimming = TextTrimming.None;
            notice.Children.Add(title); notice.Children.Add(explanation); panel.Children.Add(notice);
        }
        PortabilizationColumns(panel, out var left, out var right);
        left.Children.Add(PortabilizationText(result.Metadata == null ? "Saved outputs" : result.Metadata.AppName + " · " + result.Metadata.AppVersion, "PortabilizationOutputsTitle", 48));
        left.Children.Add(PortabilizationText(result.PayloadFolder ?? "No completed portable app folder.", "PortabilizationPayload", 58));
        left.Children.Add(PortabilizationText(result.ProjectPath ?? "No completed project.", "PortabilizationProject", 58));
        left.Children.Add(PortabilizationText("Artifacts: " + result.Artifacts.Length + " · cleanup: " + result.Cleanup.Status, "PortabilizationCleanup", 48));
        right.Children.Add(PortabilizationText("Validation: " + result.Validation, "PortabilizationValidation", 50));
        for (var index = 0; index < Math.Min(2, result.Coverage.Length); index++) right.Children.Add(PortabilizationText(result.Coverage[index].State + " · " + result.Coverage[index].Scope, "PortabilizationCoverage" + index, 44));
        right.Children.Add(PortabilizationText("Observed recipe only. Other behavior stays unverified; full coverage is in details.", "PortabilizationResultLimits", 48));
        var bar = new WrapPanel { Margin = new(0, 5, 0, 0) };
        if (result.ProjectPath != null) PortabilizationAction(bar, "Open Generated Project", "PortabilizationOpenProject", OpenPortabilizationProject);
        PortabilizationAction(bar, "Coverage And Recovery…", "PortabilizationResultDetails", () => ShowDocumentDialog("Portabilization Result And Recovery", () => JsonSerializer.Serialize(result, new JsonSerializerOptions { WriteIndented = true }), null));
        PortabilizationAction(bar, "Source And Options", "PortabilizationReturn", () => { portabilizationPreviousResult = portabilizationResult; portabilizationResult = null; portabilizationProgress = null; Render(); });
        panel.Children.Add(bar);
        if (result.Decisions.Any(d => d.Blocking)) Error.Text = result.Decisions.First(d => d.Blocking).Message;
        else if (result.Error != null) Error.Text = result.Error;
    }

    private async void RunPortabilizationAsync(bool execute)
    {
        if (NavigationBusy) return;
        PortabilizationRequest request;
        try { request = ReadPortabilizationRequest(); }
        catch (Exception error) when (error is UserInputException or JsonException or FormatException or OverflowException) { ShowError(error); return; }
        var revision = portabilizationRevision;
        var operationCancellation = new CancellationTokenSource(); auditCancellation = operationCancellation;
        if (portabilizationResult != null) portabilizationPreviousResult = portabilizationResult;
        auditBusy = true; portabilizationError = null; portabilizationResult = null;
        portabilizationProgress = new(PortabilizationStage.Planned, execute ? "Checking the isolated plan…" : "Inspecting source without execution…"); Render();
        try
        {
            var service = portabilizationServiceFactory?.Invoke() ?? new PortabilizationService(AppContext.BaseDirectory, StateDirectory);
            var plan = await Task.Run(() => service.PlanAsync(request, operationCancellation.Token), operationCancellation.Token);
            if (revision != portabilizationRevision) return;
            portabilizationPlan = plan;
            if (!execute || !plan.CanExecute) return;
            var progress = new Progress<PortabilizationProgress>(value => { if (auditBusy && revision == portabilizationRevision) { portabilizationProgress = value; Render(); } });
            var result = await Task.Run(() => service.ExecuteAsync(plan, progress, operationCancellation.Token), operationCancellation.Token);
            if (revision == portabilizationRevision)
            {
                portabilizationResult = result;
                if (result.Decisions.Any(d => d.Code == "LaunchChoiceRequired" && d.Choices.Length > 0))
                {
                    var destination = plan.Request.DestinationFolder.TrimEnd(Path.DirectorySeparatorChar, Path.AltDirectorySeparatorChar);
                    portabilizationContinuationActive = true; portabilizationContinuationSourceSha256 = plan.SourceSha256;
                    portabilizationContinuationDestination = Path.Combine(Path.GetDirectoryName(destination)!, Path.GetFileName(destination) + "-selected-" + Guid.NewGuid().ToString("N"));
                }
            }
        }
        catch (OperationCanceledException) { portabilizationError = "Operation cancelled. Review cleanup and recovery; no cleanup success is implied."; }
        catch (Exception error) { portabilizationError = error.Message; ShowError(error); }
        finally
        {
            auditBusy = false; operationCancellation.Dispose(); auditCancellation = null; Render();
            if (closingAfterCancel) Close();
        }
    }
    private PortabilizationRequest ReadPortabilizationRequest()
    {
        var sourceFile = PortabilizationDraft("Source"); var destination = portabilizationResult?.Decisions.Any(d => d.Code == "LaunchChoiceRequired" && d.Choices.Length > 0) == true ? portabilizationContinuationDestination ?? "" : PortabilizationDraft("Destination");
        if (string.IsNullOrWhiteSpace(sourceFile) || string.IsNullOrWhiteSpace(destination)) throw new UserInputException("Choose the input file and a new portable app folder.");
        int Number(string key, int fallback)
        {
            var text = PortabilizationDraft(key, fallback.ToString(CultureInfo.InvariantCulture));
            if (!int.TryParse(text, NumberStyles.None, CultureInfo.InvariantCulture, out var value) || value <= 0) throw new UserInputException("Enter a positive whole number for " + key + ".");
            return value;
        }
        string? Optional(string key) => string.IsNullOrWhiteSpace(PortabilizationDraft(key)) ? null : PortabilizationDraft(key);
        var target = PortabilizationDraft("Target", "paf") switch { "paf" => OutputMode.PafPackage, "portable" => OutputMode.PortableApps, _ => throw new UserInputException("The retained output target is invalid. Choose a format in Advanced options.") };
        var limits = new PortabilizationLimits(InstallerTimeoutSeconds: Number("InstallSeconds", 300), ExerciseTimeoutSeconds: Number("ExerciseSeconds", 30), TotalTimeoutSeconds: Number("TotalSeconds", 1200), MaxSourceBytes: checked((long)Number("SourceMiB", 4096) * 1024 * 1024), MaxCaptureBytes: checked((long)Number("CaptureMiB", 8192) * 1024 * 1024), MaxFiles: Number("MaxFiles", 50000), MaxRegistryKeys: Number("MaxKeys", 10000), MaxRegistryValues: Number("MaxValues", 100000), MaxDepth: Number("MaxDepth", 32));
        if (PortabilizationDraft("Arguments").Length > 32768) throw new UserInputException("Installer arguments exceed 32 KiB.");
        string[] arguments = string.IsNullOrWhiteSpace(PortabilizationDraft("Arguments")) ? [] : JsonSerializer.Deserialize<string[]>(PortabilizationDraft("Arguments")) ?? throw new UserInputException("Use a JSON string array for installer arguments.");
        if (arguments.Length > 64 || arguments.Any(value => value == null || value.Length > 4096 || value.Any(char.IsControl))) throw new UserInputException("Installer arguments require up to 64 printable strings.");
        if (!bool.TryParse(PortabilizationDraft("KeepScratch", "false"), out var keepScratch)) throw new UserInputException("The retained recovery setting is invalid. Review Advanced options.");
        return new(sourceFile, destination, target, Optional("Launch"), Optional("Recipe"), limits, keepScratch, AppName: Optional("Name") ?? projectSession?.Project.Name, AppVersion: Optional("Version") ?? projectSession?.Authoring.AppVersion, Publisher: Optional("Publisher"), SourceSha256: portabilizationContinuationActive ? portabilizationContinuationSourceSha256 : Optional("SourceSha256")) { InstallerArguments = arguments.ToImmutableArray() };
    }

    private async void OpenPortabilizationProject()
    {
        if (NavigationBusy || portabilizationResult?.ProjectPath is not { } projectPath || !await ResolveUnsavedProjectAsync()) return;
        try
        {
            Scanning(true);
            var next = await Task.Run(() => ProjectSession.OpenFile(projectPath));
            var nextExecutables = await Task.Run(() => InputRules.Executables(next.SourceRoot));
            projectSession = next; RestoreSessionViews(); executables = nextExecutables;
            auditPanelOpen = false; showingHome = false; idePage = "Guided"; pendingWorkflowIntent = null; InvalidateReviewedPlan();
        }
        catch (Exception error) { ShowError(error); }
        finally { Scanning(false); Render(); }
    }
    private void PortabilizationPrimaryAction()
    {
        if (auditBusy) return;
        if (portabilizationResult?.Decisions.Any(d => d.Code == "LaunchChoiceRequired" && d.Choices.Contains(PortabilizationDraft("Launch"))) == true) { RunPortabilizationAsync(true); return; }
        var portableFolder = portabilizationResult?.Artifacts.FirstOrDefault(a => a.Kind == "PortableFolder")?.Path;
        var installerFolder = portabilizationResult?.Artifacts.FirstOrDefault(a => a.Kind == "PortableInstaller") is { } installer ? Path.GetDirectoryName(installer.Path) : null;
        if ((portableFolder ?? installerFolder ?? portabilizationResult?.PayloadFolder) is { } folder)
        {
            try { InputRules.SafePath(folder); if (!Directory.Exists(folder)) throw new UserInputException("The captured folder is unavailable; review retained paths."); System.Diagnostics.Process.Start(new System.Diagnostics.ProcessStartInfo(folder) { UseShellExecute = true }); }
            catch (Exception error) { ShowError(error); }
        }
        else RunPortabilizationAsync(true);
    }
    private void ResetPortabilizationView()
    {
        portabilizationRevision++; portabilizationPlan = null; portabilizationResult = null; portabilizationPreviousResult = null; portabilizationProgress = null;
        portabilizationError = null; portabilizationContinuationDestination = portabilizationContinuationSourceSha256 = null; portabilizationContinuationActive = false; portabilizationOptionsOpen = false; portabilizationOptionsPage = 0; portabilizationLegacyAudit = false;
    }
}
