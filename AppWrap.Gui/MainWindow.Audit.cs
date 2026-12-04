using System.IO;
using System.Windows.Automation;
using System.Windows;
using System.Windows.Controls;
using AppWrap.Build;
using AppWrap.Build.Audit;
using AppWrap.Build.Pipeline;
using AppWrap.Core;
using AppWrap.Core.Audit;
using AppWrap.Core.Wizard;
using Microsoft.Win32;

namespace AppWrap.Gui;

public partial class MainWindow
{
    // Automatic conversion uses the shared coordinator. Legacy expert audit remains
    // an explicitly separate Advanced tool with its original observation boundary.
    private bool auditPanelOpen;
    private bool auditIsolated = true;
    private int auditFindingPage;
    private bool auditBusy;
    private string auditFile = "";
    private string? auditLaunchExecutable;
    private AuditReport? auditReport;
    private RuntimeAuditResult? runtimeAuditEvidence;
    private string runtimeAuditBoundary = "Not Run";
    private string? auditNote;
    private CancellationTokenSource? auditCancellation;

    private void OpenAuditPanel()
    {
        if (NavigationBusy) return;
        CommitNavigationViews(); taskDeskUtility = null;
        portabilizationLegacyAudit = false;
        showingHome = false; idePage = "Guided"; finished = false;
        auditLaunchExecutable = null;
        auditNote = null;
        auditPanelOpen = true;
        Render();
    }

    private void RenderAuditPanel(StackPanel panel)
    {
        if (portabilizationLegacyAudit) RenderLegacyAuditPanel(panel);
        else RenderPortabilizationPanel(panel);
    }

    private void RenderLegacyAuditPanel(StackPanel panel)
    {
        var automatic = SmallButton("Return To Automatic Workflow", "PortabilizationReturnFromExpert");
        automatic.Click += (_, _) => { if (!auditBusy) { portabilizationLegacyAudit = false; Render(); } }; panel.Children.Add(automatic);
        StepLabel.Text = "CONVERT TO PORTABLE";
        StepTopic.Text = "Audit a setup or zip";
        Question.Text = "Audit a setup file or portable zip";
        Hint.Text = "Static review reads source without executing it. Runtime audit is a separate, explicit action: choose Sandboxie isolation (AppWrap will not run the source on the host as a fallback) or explicit host observation. Limited observed roots and registry coverage cannot prove confinement or complete cleanup. Draft profiles require review before use.";
        NextButton.Visibility = Visibility.Collapsed;
        BackButton.Visibility = Visibility.Collapsed;

        panel.Children.Add(Label("Setup .exe / .msi, or portable .zip"));
        var fileRow = new Grid { Margin = new(0, 0, 0, 10) };
        fileRow.ColumnDefinitions.Add(new());
        fileRow.ColumnDefinitions.Add(new() { Width = GridLength.Auto });
        var fileText = Identify(new TextBox { Text = auditFile, ToolTip = "Type or paste the setup file or portable zip to audit, or use Choose file…", Style = null, BorderThickness = new(0), Background = System.Windows.Media.Brushes.Transparent, FontFamily = MonoFont, IsEnabled = !auditBusy, Padding = new(0, 6, 8, 6), FontSize = 16, VerticalContentAlignment = VerticalAlignment.Center }, "AuditSourceFile");
        fileText.SetResourceReference(Control.ForegroundProperty, "Text");
        fileRow.Children.Add(fileText);
        WirePathCommit(fileText, text =>
        {
            if (auditBusy) return;
            var file = WizardPaths.NormalizePathText(text);
            if (WizardPaths.SamePath(file, auditFile)) { Render(); return; }
            auditFile = file; auditReport = null; auditLaunchExecutable = null; auditNote = null; Render();
        });
        var choose = Identify(new Button { Content = "Choose file…", Padding = new(12, 6, 12, 6), MinHeight = 40, FontSize = 16, IsEnabled = !auditBusy }, "AuditChooseFile");
        choose.Click += (_, _) =>
        {
            var dialog = new OpenFileDialog { Title = "Choose the setup file or portable zip to audit", Filter = "Setup and portable files|*.exe;*.msi;*.zip", CheckFileExists = true };
            if (dialog.ShowDialog(this) == true) { auditFile = dialog.FileName; auditReport = null; auditLaunchExecutable = null; auditNote = null; Render(); }
        };
        Grid.SetColumn(choose, 1); fileRow.Children.Add(choose);
        var fileCard = new Border { Child = fileRow, CornerRadius = new(4), Padding = new(10, 4, 4, 4), BorderThickness = new(1), Margin = new(0, 0, 0, 10) };
        fileCard.SetResourceReference(Border.BackgroundProperty, "InputSurface"); fileCard.SetResourceReference(Border.BorderBrushProperty, "Border");
        panel.Children.Add(fileCard);

        var extension = Path.GetExtension(auditFile).ToLowerInvariant();
        var hasCurrentZipAudit = extension == ".zip" && auditReport is not null
            && WizardPaths.SamePath(auditReport.SourcePath, auditFile);
        var hasZipLaunchChoices = false;
        if (hasCurrentZipAudit)
        {
            var launchChoices = auditReport!.Findings
                .Where(f => f.Kind == AuditFindingKind.Executable)
                .Select(f => f.Subject.Replace('\\', '/'))
                .Distinct(StringComparer.OrdinalIgnoreCase)
                .ToList();
            hasZipLaunchChoices = launchChoices.Count > 0;
            panel.Children.Add(Label("App executable to run in Sandboxie"));
            if (launchChoices.Count == 0)
            {
                auditNote = "The static audit found no executable in this zip.";
            }
            else
            {
                var launchChoice = new ComboBox { ItemsSource = launchChoices, MinHeight = 36, Margin = new(0, 0, 0, 10), IsEnabled = !auditBusy };
                AutomationProperties.SetName(launchChoice, "App executable to run in Sandboxie");
                AutomationProperties.SetHelpText(launchChoice, "Choose one executable from the portable zip payload.");
                var selected = auditLaunchExecutable ?? auditReport!.MainExecutable;
                if (selected is not null && launchChoices.Contains(selected, StringComparer.OrdinalIgnoreCase))
                    launchChoice.SelectedItem = launchChoices.First(x => string.Equals(x, selected, StringComparison.OrdinalIgnoreCase));
                launchChoice.SelectionChanged += (_, _) =>
                {
                    auditLaunchExecutable = launchChoice.SelectedItem as string;
                };
                panel.Children.Add(launchChoice);
            }
        }

        var bar = new StackPanel { Orientation = Orientation.Horizontal, Margin = new(0, 0, 0, 8) };
        var runStatic = SmallButton(auditBusy ? "Auditing…" : "Run static audit", "AuditRunStatic");
        runStatic.IsEnabled = !auditBusy;
        runStatic.Click += (_, _) => RunStaticAuditAsync();
        bar.Children.Add(runStatic);
        if (extension is ".exe" or ".msi" or ".zip")
        {
            var runRuntime = SmallButton("Run sandbox audit", "AuditRunRuntime");
            runRuntime.IsEnabled = !auditBusy && (extension != ".zip" || (hasCurrentZipAudit && hasZipLaunchChoices));
            runRuntime.Click += (_, _) => RunRuntimeAuditAsync();
            bar.Children.Add(runRuntime);
        }
        if (extension == ".zip" && !hasCurrentZipAudit)
        {
            var chooseApp = new TextBlock { Text = "Run the static audit first; it lists the app executables you can run in Sandboxie.", FontSize = 12, TextWrapping = TextWrapping.Wrap, Margin = new(0, 0, 0, 8) };
            chooseApp.SetResourceReference(TextBlock.ForegroundProperty, "Muted");
            panel.Children.Add(chooseApp);
        }
        if (auditBusy)
        {
            var cancel = SmallButton("Cancel audit", "AuditCancel");
            cancel.Click += (_, _) => auditCancellation?.Cancel();
            bar.Children.Add(cancel);
        }
        if (auditReport is not null && !auditBusy)
        {
            var draft = SmallButton("Review draft profile", "AuditReviewDraft");
            draft.Click += (_, _) => ReviewAuditDraft();
            bar.Children.Add(draft);
        }
        var back = SmallButton("Back", "AuditBack");
        back.IsEnabled = !auditBusy;
        back.Click += (_, _) => { auditPanelOpen = false; Render(); };
        bar.Children.Add(back);
        panel.Children.Add(bar);

        if (auditBusy)
        {
            var running = new TextBlock { Text = "Auditing… the static pass only reads the source; the runtime pass runs the installer or selected app inside its chosen boundary and records its file and registry changes.", FontSize = 16, TextWrapping = TextWrapping.Wrap };
            running.SetResourceReference(TextBlock.ForegroundProperty, "Muted");
            panel.Children.Add(running);
            return;
        }
        if (auditNote is not null)
        {
            var note = new TextBlock { Text = auditNote, FontSize = 16, TextWrapping = TextWrapping.Wrap, Margin = new(0, 0, 0, 8) };
            note.SetResourceReference(TextBlock.ForegroundProperty, "Muted");
            panel.Children.Add(note);
        }
        if (runtimeAuditEvidence is { } evidence)
        {
            var details = SmallButton("Runtime Coverage And Cleanup…", "RuntimeAuditEvidence"); details.Click += (_, _) => ShowDocumentDialog("Runtime Observation Evidence", () =>
                "Boundary: " + runtimeAuditBoundary + "\nLifetime Complete: " + evidence.LifetimeComplete + "\nCleanup: " + (evidence.Cleanup?.Status ?? "Unknown") + "\n" +
                string.Join("\n", (evidence.CoverageIssues ?? []).Select(c => c.Area + " · " + c.Path + " · " + c.Reason)) + "\n" +
                string.Join("\n", (evidence.Cleanup?.RetainedPaths ?? []).Select(p => "Retained: " + p)) + "\n" + string.Join("\n", evidence.Cleanup?.Warnings ?? []) +
                "\nObserved roots are limited. Shared host changes cannot be attributed exclusively to this app. Sandboxie network-file restrictions do not establish general network isolation. Host execution does not automatically uninstall the app.", null); panel.Children.Add(details);
        }
        if (auditReport is { } report)
        {
            var summary = new TextBlock
            {
                Text = $"{report.Findings.Count} finding(s)" + (report.HasHardWarnings ? $" — {report.Findings.Count(f => f.HardWarning)} HARD WARNING(S): services/drivers cannot be made portable by the launcher." : "."),
                FontSize = 16, FontWeight = FontWeights.SemiBold, TextWrapping = TextWrapping.Wrap, Margin = new(0, 4, 0, 4),
            };
            summary.SetResourceReference(TextBlock.ForegroundProperty, report.HasHardWarnings ? "Error" : "Text");
            panel.Children.Add(summary);
            foreach (var finding in report.Findings.Skip(auditFindingPage * UiRowsPerPage).Take(UiRowsPerPage))
            {
                var text = $"{finding.Kind}: {finding.Subject} — {finding.Detail}";
                var line = SmallButton("Finding Details…", "AuditFinding"); line.Content = new TextBlock { Text = text.Length > 260 ? text[..260] + "…" : text, TextWrapping = TextWrapping.Wrap, MaxHeight = 66, TextTrimming = TextTrimming.CharacterEllipsis };
                line.Click += (_, _) => ShowDocumentDialog("Audit Finding", () => text, null); panel.Children.Add(line);
            }
            var pages = new WrapPanel(); var previous = SmallButton("Previous Findings", "AuditPrevious"); previous.Click += (_, _) => { auditFindingPage = Math.Max(0, auditFindingPage - 1); Render(); }; var next = SmallButton("Next Findings", "AuditNext"); next.Click += (_, _) => { auditFindingPage = Math.Min(Math.Max(0, (report.Findings.Count - 1) / UiRowsPerPage), auditFindingPage + 1); Render(); }; pages.Children.Add(previous); pages.Children.Add(next); panel.Children.Add(pages);        }
    }

    private async void RunStaticAuditAsync()
    {
        if (auditBusy) return;
        if (string.IsNullOrEmpty(auditFile) || !File.Exists(auditFile)) { Error.Text = "Choose the setup file or portable zip to audit first."; return; }
        AddActivity("Static Audit Started", auditFile);
        auditBusy = true; auditReport = null; auditNote = null; auditCancellation = new();
        Render();
        Exception? auditFailure = null;
        try
        {
            var file = auditFile;
            var token = auditCancellation.Token;
            var extension = Path.GetExtension(file).ToLowerInvariant();
            auditReport = extension switch
            {
                ".zip" => await Task.Run(() => StaticAuditor.AuditZip(file, Path.Combine(StateDirectory, "Audit", Path.GetFileNameWithoutExtension(file) + "-" + Guid.NewGuid().ToString("N")[..8]), token), token),
                ".msi" => await Task.Run(() => StaticAuditor.AuditMsi(file, new WindowsMsiReader()), token),
                ".exe" => await Task.Run(() => StaticAuditor.AuditExe(file), token),
                _ => throw new UserInputException("Choose a setup .exe or .msi, or a portable .zip."),
            };
            auditLaunchExecutable = auditReport.MainExecutable;
            auditNote = "Static audit complete. Review the findings, then review the draft profile — it stays untrusted until you save it in the profile workspace.";
        }
        catch (OperationCanceledException error) { auditFailure = error; auditNote = "Static Audit Cancelled — Review Cleanup Separately"; }
        catch (Exception error)
        {
            auditFailure = error;
            auditNote = "Static Audit Incomplete (" + error.GetType().Name + "): " + error.Message;
            AddActivity("Static Audit Incomplete", error.GetType().Name);
        }
        finally { auditBusy = false; auditCancellation?.Dispose(); auditCancellation = null; Render(); if (auditFailure != null) ShowError(auditFailure); if (closingAfterCancel) Close(); }
    }

    private async void RunRuntimeAuditAsync()
    {
        if (auditBusy) return;
        if (string.IsNullOrEmpty(auditFile) || !File.Exists(auditFile)) { Error.Text = "Choose the setup file or portable zip to audit first."; return; }
        var extension = Path.GetExtension(auditFile).ToLowerInvariant();
        var launch = extension == ".zip" ? auditLaunchExecutable ?? auditReport?.MainExecutable : null;
        if (extension == ".zip" && (auditReport is null || !WizardPaths.SamePath(auditReport.SourcePath, auditFile)))
        {
            Error.Text = "Run the static audit first so AppWrap can extract the zip and choose its app executable.";
            return;
        }
        if (extension == ".zip" && string.IsNullOrWhiteSpace(launch))
        {
            Error.Text = "Choose the app executable to run in Sandboxie.";
            return;
        }
        AddActivity(auditIsolated ? "Runtime Isolation Requested" : "Host Runtime Review Requested", auditFile);
        var payloadOutputDirectory = extension == ".zip"
            ? Path.Combine(StateDirectory, "Audit", Path.GetFileNameWithoutExtension(auditFile) + "-runtime-" + Guid.NewGuid().ToString("N")[..8])
            : null;
        var request = new RuntimeAuditRequest(auditFile, launch, PayloadOutputDirectory: payloadOutputDirectory);
        var isolated = auditIsolated || extension == ".zip";
        var operationCancellation = new CancellationTokenSource();
        var token = operationCancellation.Token;
        auditBusy = true; auditNote = null; runtimeAuditEvidence = null; auditCancellation = operationCancellation;
        Render();
        Exception? auditFailure = null;
        try
        {
            RuntimeAuditResult runtime;
            if (isolated)
            {
                // Provider detection, static inspection and initial snapshots all
                // run off the dispatcher, including their synchronous prefixes.
                runtime = await Task.Run(async () =>
                {
                    var provider = new SandboxieProvider();
                    if (!provider.IsAvailable) throw new UserInputException("Requested isolation is unavailable. No installer was launched. Configure Sandboxie separately or explicitly select host observation.");
                    return await RuntimeAuditor.RunSandboxedAsync(request, provider, new WindowsMsiReader(), token).ConfigureAwait(false);
                }, token);
            }
            else
            {
                if (MessageBox.Show(this, "Execute this vendor installer and installed application on this computer? Host registry/system changes may remain. Observation is limited and AppWrap does not uninstall the application.", "Authorize Host Runtime Observation", MessageBoxButton.OKCancel, MessageBoxImage.Warning, MessageBoxResult.Cancel) != MessageBoxResult.OK)
                { auditNote = "Host Observation Not Started — Authorization Cancelled"; return; }
                runtime = await Task.Run(() => RuntimeAuditor.RunAsync(request, token), token);
            }
            runtimeAuditEvidence = runtime; runtimeAuditBoundary = isolated ? "Sandboxie Isolation" : "Explicit Host Observation";
            auditReport = runtime.Report;
            auditLaunchExecutable = runtime.Report.MainExecutable;
            auditNote = $"{runtimeAuditBoundary}: installer exit {runtime.InstallerExitCode?.ToString() ?? "unknown"}; lifetime complete {runtime.LifetimeComplete}; coverage issues {runtime.CoverageIssues?.Count ?? 0}; cleanup {runtime.Cleanup?.Status ?? "Unknown"}. {runtime.CleanupWarning}" + (extension == ".zip" ? $" The extracted payload was kept at {runtime.Report.PayloadFolder}." : "");
        }
        catch (OperationCanceledException error) { auditFailure = error; auditNote = "Runtime Observation Cancelled — Cleanup Is Not Implied"; }
        catch (Exception error)
        {
            // Expected timeout/native failures and other operation failures keep
            // their original type and attached cleanup evidence at this boundary.
            auditFailure = error;
            auditNote = "Runtime Observation Incomplete (" + error.GetType().Name + "): " + error.Message;
            AddActivity("Runtime Observation Incomplete", error.GetType().Name);
        }
        finally { auditBusy = false; operationCancellation.Dispose(); auditCancellation = null; Render(); if (auditFailure != null) ShowError(auditFailure); if (closingAfterCancel) Close(); }
    }

    /// <summary>
    /// Synthesizes the draft profile from the current findings and loads it
    /// into the profile workspace (imports never grant trust), pointing the
    /// wizard at the audited payload when one is on disk. The user reviews
    /// and saves the draft in the workspace before it can build.
    /// </summary>
    private async void ReviewAuditDraft()
    {
        if (auditReport is not { } report) return;
        var draft = AuditProfileSynthesizer.Synthesize(report);

        var payload = report.PayloadFolder;
        var changeSource = payload != null && Directory.Exists(payload);
        await WorkflowStart.RunAfterSourceAcceptedAsync(() => changeSource ? AcceptSourceAsync(payload!) : Task.FromResult(true), () =>
        {
            if (changeSource)
            {
                executables = [];
                if (string.IsNullOrWhiteSpace(name)) name = Path.GetFileNameWithoutExtension(report.SourcePath);
            }
            projectSession?.RevokeRuntimeApprovals(); InvalidateReviewedPlan();
            profileState.LoadProfile(draft.Profile); configurePortable = true; StoreAllProfileDocuments();
            auditPanelOpen = false; step = 0; auditNote = null; Render();
        });
    }
}
