using System.IO;
using System.Windows;
using System.Windows.Controls;
using AppWrap.Build;
using AppWrap.Build.Audit;
using AppWrap.Build.Pipeline;
using AppWrap.Core;
using AppWrap.Core.TestHarness;
using Microsoft.Win32;

namespace AppWrap.Gui;
public partial class MainWindow
{
    private bool testPanelOpen, testBusy, testIsolated = true, hostTestAcknowledged;
    private TestRunMode testMode = TestRunMode.Portable;
    private string testFolder = "";
    private TestReport? testReport;
    private string? testReportFile, testNote;
    private CancellationTokenSource? testCancellation;
    private void OpenTestPanel()
    { testMode = IsPaf ? TestRunMode.PafPackage : TestRunMode.Portable; testFolder = IsPaf ? PafDestination : ""; testReport = null; testNote = null; testPanelOpen = true; idePage = "Guided"; Render(); }
    private void RenderTestPanel(StackPanel panel)
    {
        StepLabel.Text = testIsolated ? "Test · Requested Isolation" : "Test · Host Observation";
        Question.Text = "Observe A Built Package";
        Hint.Text = "Explicit Test Only · Watched Roots Are Limited · No Observed Change Does Not Prove Confinement";
        NextButton.Visibility = BackButton.Visibility = Visibility.Collapsed;
        var boundary = new ComboBox { ItemsSource = new[] { "Isolated — Existing Sandboxie-Plus Required", "Host Observation — Executes On This Computer" }, SelectedIndex = testIsolated ? 0 : 1, IsEnabled = !testBusy };
        boundary.SelectionChanged += (_, _) => { testIsolated = boundary.SelectedIndex == 0; hostTestAcknowledged = false; Render(); }; panel.Children.Add(boundary);
        if (!testIsolated)
        {
            var ack = new CheckBox { Content = "I Authorize This Package To Execute On This Computer; Redirected Environment Is Not Isolation", IsChecked = hostTestAcknowledged, FontSize = 16 };
            ack.Checked += (_, _) => hostTestAcknowledged = true; ack.Unchecked += (_, _) => hostTestAcknowledged = false; panel.Children.Add(ack);
        }
        var mode = new ComboBox { ItemsSource = Enum.GetValues<TestRunMode>(), SelectedItem = testMode, IsEnabled = !testBusy }; mode.SelectionChanged += (_, _) => { if (mode.SelectedItem is TestRunMode selected) testMode = selected; }; panel.Children.Add(mode);
        TextField(panel, "Built Package Folder", testFolder, value => testFolder = value);
        var actions = new WrapPanel(); var choose = SmallButton("Choose Folder…", "TestChooseFolder"); choose.IsEnabled = !testBusy; choose.Click += (_, _) => { var dialog = new OpenFolderDialog { Title = "Choose Built Package Folder" }; if (dialog.ShowDialog(this) == true) { testFolder = dialog.FolderName; Render(); } }; actions.Children.Add(choose);
        var run = SmallButton(testBusy ? "Running…" : "Run Selected Observation", "TestRun"); run.IsEnabled = !testBusy; run.Click += async (_, _) => await RunTestAsync(); actions.Children.Add(run);
        var cancel = SmallButton(testBusy ? "Cancel Test" : "Done", "TestDone"); cancel.Click += (_, _) => { if (testBusy) testCancellation?.Cancel(); else { testPanelOpen = false; Render(); } }; actions.Children.Add(cancel); panel.Children.Add(actions);
        if (testNote != null) panel.Children.Add(Label(testNote));
        if (testReport is { } report)
        {
            panel.Children.Add(Label($"{report.Verdict} · Boundary: {report.Boundary} · Lifetime Complete: {report.LifetimeComplete} · Coverage Issues: {report.CoverageIssues?.Count ?? 0}"));
            var detail = string.Join("\n", new[] { "A Pass applies only to the declared observations. Shared host changes cannot be attributed exclusively to this application.", "Report: " + testReportFile, "Cleanup: " + report.Cleanup?.Status }
                .Concat((report.Cleanup?.RetainedPaths ?? []).Select(p => "Retained: " + p))
                .Concat((report.CoverageIssues ?? []).Select(c => c.Area + " · " + c.Path + " · " + c.Reason))
                .Concat(report.DetectedWrites.Select(w => w.Root + " · " + w.Path + " · " + w.Change))
                .Concat(report.RegistryChangeList.Select(w => w.KeyPath + " · " + w.Change)));
            var details = SmallButton("Observation Details…", "TestDetails"); details.Click += (_, _) => ShowDocumentDialog("Observation Evidence", () => detail, null); panel.Children.Add(details);
        }
    }
    private async Task RunTestAsync()
    {
        if (testBusy) return;
        if (!testIsolated && !hostTestAcknowledged) { Error.Text = "Explicit host-execution authorization is required."; return; }
        testBusy = true; testReport = null; testNote = "Observation Running — Cleanup And Coverage Not Yet Established"; testCancellation = new(); Render();
        AddActivity(testIsolated ? "Isolation Requested" : "Authorized Host Observation", testFolder);
        Exception? failure = null;
        try
        {
            var reports = Path.Combine(StateDirectory, "TestReports"); Directory.CreateDirectory(reports);
            var request = new TestRunRequest(name, testMode, testFolder, Path.Combine(reports, "test-" + Guid.NewGuid().ToString("N") + ".json"));
            TestRunResult result;
            if (testIsolated)
            {
                var provider = new SandboxieProvider();
                if (!provider.IsAvailable) throw new UserInputException("Requested isolation is unavailable. No package was launched; install/configure Sandboxie separately or explicitly choose host observation.");
                result = await Task.Run(() => AppWrap.Build.TestHarness.RunSandboxieAsync(request, provider, testCancellation.Token, new WindowsRegistrySnapshotProvider()));
            }
            else result = await Task.Run(() => AppWrap.Build.TestHarness.RunAsync(request, new ProcessTestRunner(), testCancellation.Token, new WindowsRegistrySnapshotProvider(), null));
            AddActivity("Observation " + result.Report.Verdict, result.ReportPath);
            testReport = result.Report; testReportFile = result.ReportPath; testNote = result.CleanupWarning ?? "Observation Finished — Review Coverage, Lifetime And Cleanup In The Report";
        }
        catch (Exception error) { failure = error; testNote = error is OperationCanceledException ? "Cancelled — Cleanup Is Reported Separately" : "Incomplete — No Successful Observation Claimed"; }
        finally { testBusy = false; testCancellation.Dispose(); testCancellation = null; Render(); if (failure != null) ShowError(failure); if (closingAfterCancel) Close(); }
    }
}
