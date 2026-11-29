using System.Collections;
using System.Reflection;
using System.Text.Json;
using System.Text.Json.Nodes;
using System.Windows;
using System.Windows.Automation;
using System.Windows.Controls;
using System.Windows.Controls.Primitives;
using System.Windows.Documents;
using System.Windows.Media;
using System.Windows.Threading;

namespace AppWrap.GuiQualification;
internal static class CaseDriver
{
    public static Exception? DispatcherFailure;
    public static readonly string[] Limitations = ["Controlled detached owned Content rendering at 96DPI; not real HWND/monitor DPI/native chrome/foreground/input.", "Loaded is explicitly raised; OnStartup/App.Run and SourceInitialized/native sizing are not exercised.", "No global keyboard, accessibility/screen-reader, OS picker, save/discard/cancel dialog, build, audit, test or installer qualification.", "Template clipping observations require manual image review; separate popup/window roots unexamined.", "Product Window.Close/normal dirty teardown is not proof; supervisor records shutdown timeout separately."];
    static readonly HashSet<string> ClickIds = ["WorkflowSetup", "WorkflowMakePortable", "WorkflowPackageAlreadyPortable", "Home", "Back", "Next", "UsePendingWorkflow", "TemplateOpen", "AuditOpen", "ProjectConfigOpen", "SourceToolsPrevious", "SourceToolsNext"];
    static readonly HashSet<string> CheckIds = ["AlsoPortableInstaller", "PortableReadinessAlreadyPortable", "PortableReadinessConfigure", "StartMenuShortcut", "DesktopShortcut", "OfferLaunch", "OfferStartup", "OfferWebsite"];
    static readonly HashSet<string> TextIds = ["AppName", "AppVersion", "OutputPath", "OutputFolder", "SourceFolder"];
    static readonly HashSet<string> Navigation = ["Home", "Guided", "Project", "Standard Setup", "Portable Profile", "Documents", "Activity"];
    static readonly BindingFlags Private = BindingFlags.Instance | BindingFlags.NonPublic;
    public static void Validate(CaseSet set)
    {
        if (set.SchemaVersion != 1 || set.Cases is null || set.Cases.Length is < 1 or > 16) throw new IOException("Need schema1 and1..16 finite cases.");
        var ids = new HashSet<string>(StringComparer.Ordinal);
        foreach (var c in set.Cases)
        {
            if (!ids.Add(c.Id) || c.Id.Length is < 1 or > 50 || c.Id.Any(ch => !char.IsAsciiLetterOrDigit(ch) && ch != '-') || c.Actions is null || c.Actions.Length is < 1 or > 48) throw new IOException("Unsafe/duplicate case identity or action budget.");
            if (c.Actions.Where(a => a.Kind == "capture").Select(a => a.Id).Distinct(StringComparer.Ordinal).Count() != c.Actions.Count(a => a.Kind == "capture")) throw new IOException("Capture names must be unique per case.");
            if (c.Actions.Count(a => a.Kind == "capture") is < 1 or > 12) throw new IOException("Each case needs1..12 captures.");
            foreach (var a in c.Actions)
            {
                if (a.Value?.Length > 1024 || a.Fixture?.Length > 256 || a.Expect?.Count > 32 || a.Present?.Length > 32 || a.Absent?.Length > 32 || a.ComparePaths?.Length > 32) throw new IOException("Action budget exceeded.");
                bool valid = a.Kind switch {
                    "click" => a.Id != null && ClickIds.Contains(a.Id), "check" => a.Id != null && CheckIds.Contains(a.Id) && a.Value is "true" or "false",
                    "text" => a.Id != null && TextIds.Contains(a.Id) && a.Value != null,
                    "select" => a.Id is "ComplexityPicker" or "ProjectNavigator" or "Appearance" && a.Value != null,
                    "source" or "load-project" => a.Fixture != null,
                    "test-view" or "save-reopen" or "assert-home" => true,
                    "capture" => a.Id != null && a.Id.Length <= 50 && a.Id.All(ch => char.IsAsciiLetterOrDigit(ch) || ch == '-') && a.Value is "minimum" or "broad",
                    "assert" or "remember" or "assert-unchanged" or "assert-output-names" => true,
                    "assert-output-summary" => a.Id == "SourceOutputSummary" && a.Value is { Length: > 0 },
                    "next-until" => a.Value is "Details" or "Launch" or "PortableSettings" or "Shortcuts" or "FinishOptions" or "Branding" or "OutputReview",
                    _ => false };
                if (!valid) throw new IOException("Action/target is outside the closed navigation contract: " + a.Kind + "/" + a.Id);
            }
        }
    }
    public static async Task<int> Run(Window window, CaseSpec spec, ChildRequest request, StartupSuppression suppressed)
    {
        using var deadline = new CancellationTokenSource(TimeSpan.FromSeconds(30)); var token = deadline.Token;
        bool sourceInitialized = PresentationSource.FromVisual(window) != null; window.SourceInitialized += (_, _) => sourceInitialized = true;
        suppressed.RequireWindow(window);
        window.RaiseEvent(new RoutedEventArgs(FrameworkElement.LoadedEvent, window));
        suppressed.RequireWindow(window);
        if (window.Content is not FrameworkElement root) throw new IOException("Actual owned content root is absent.");
        var inherited = new[] { TextElement.FontSizeProperty, TextElement.FontFamilyProperty, TextElement.FontWeightProperty, TextElement.FontStyleProperty, TextElement.FontStretchProperty, TextElement.ForegroundProperty }
            .Where(dp => DependencyPropertyHelper.GetValueSource(root, dp).BaseValueSource == BaseValueSource.Inherited).ToArray();
        var resolvedInheritance = inherited.ToDictionary(dp => dp, dp => root.GetValue(dp));
        // Unshown Window's effective visibility can suppress its descendants. Detach only actual content.
        // Keep actual resolved inherited values/resources; never substitute a fake theme/visual tree.
        window.Content = null; root.Resources.MergedDictionaries.Add(window.Resources);
        foreach (var pair in resolvedInheritance) root.SetValue(pair.Key, pair.Value);
        var events = new List<object>(); JsonElement? remembered = null; int captures = 0; bool sourceAccepted = false;
        try
        {
            await Settle();
            foreach (var action in spec.Actions)
            {
                suppressed.RequireWindow(window);
                token.ThrowIfCancellationRequested(); if (DispatcherFailure != null) throw new IOException("Dispatcher operation failed.", DispatcherFailure);
                if (sourceInitialized) throw new IOException("Unexpected native Window source initialization.");
                switch (action.Kind)
                {
                    case "source":
                        if (Field(window, "projectSession") != null) throw new IOException("Source replacement could open a dirty dialog; use a fresh case.");
                        string source = Trust.Within(request.Fixtures, action.Fixture!); ValidateSourceProjects(source, request.Fixtures);
                        if (Invoke(window, "AcceptSourceAsync", source) is not Task<bool> accepting || !await accepting.WaitAsync(token)) throw new IOException("Actual source acceptance was refused/cancelled."); sourceAccepted = true; break;
                    case "load-project":
                        if (Field(window, "projectSession") != null) throw new IOException("Only initial non-dialog session loading is allowed.");
                        string project = Trust.Within(request.Fixtures, action.Fixture!); ValidateProjectFile(project, request.Fixtures);
                        var type = window.GetType().Assembly.GetReferencedAssemblies().Single(a => a.Name == "AppWrap.Core");
                        var core = Assembly.Load(type); var sessionType = core.GetType("AppWrap.Core.Projects.ProjectSession", true)!;
                        object session = sessionType.GetMethod("OpenFile", [typeof(string)])!.Invoke(null, [project])!;
                        string sourceRoot = (string)sessionType.GetProperty("SourceRoot")!.GetValue(session)!;
                        if (!Trust.Inside(Trust.PathCheck(sourceRoot), request.Fixtures)) throw new IOException("Saved source escaped fixture closure.");
                        SetField(window, "projectSession", session); Invoke(window, "RestoreSessionViews"); SetField(window, "showingHome", false); SetField(window, "idePage", "Guided"); Invoke(window, "Render"); break;
                    case "assert-home":
                        AssertHome(root); break;
                    case "test-view":
                        if (!sourceAccepted || Field(window, "testReport") != null || Field(window, "testBusy") is true) throw new IOException("Embedded test-view adapter needs fresh accepted source and no report/activity.");
                        Invoke(window, "OpenTestPanel"); events.Add(new { adaptation = "Approved hardcoded OpenTestPanel view-only reflection; no finish-button reachability/test execution proof" }); break;
                    case "save-reopen":
                        object currentSession = Field(window, "projectSession") ?? throw new IOException("A real session is required for explicit model persistence.");
                        Invoke(window, "CommitProfileViews"); Invoke(window, "CommitOutputChoices");
                        string saved = Path.Combine(request.Output, "saved-project-" + Guid.NewGuid().ToString("N") + ".json");
                        currentSession.GetType().GetMethod("SaveAs", [typeof(string), typeof(bool)])!.Invoke(currentSession, [saved, false]);
                        object reopened = currentSession.GetType().GetMethod("OpenFile", [typeof(string)])!.Invoke(null, [saved])!;
                        string retainedSource = (string)reopened.GetType().GetProperty("SourceRoot")!.GetValue(reopened)!;
                        if (!Trust.Inside(Trust.PathCheck(retainedSource), request.Fixtures)) throw new IOException("Saved/reopened source escaped the owned fixture.");
                        SetField(window, "projectSession", reopened); Invoke(window, "RestoreSessionViews"); Invoke(window, "Render");
                        events.Add(new { adaptation = "Explicit canonical ProjectSession SaveAs/OpenFile, no save dialog UX proof", path = saved, sha256 = Trust.Hash(Trust.ReadBytes(saved, 2 * 1024 * 1024)) }); break;
                    case "click": Click(window, root, action.Id!); break;
                    case "check":
                        if (Find(root, action.Id!) is not ToggleButton toggle) throw new IOException("Expected actual toggle control."); toggle.IsChecked = action.Value == "true"; break;
                    case "text":
                        if (Find(root, action.Id!) is not TextBox text) throw new IOException("Expected actual editable text control.");
                        string value = action.Value!.Replace("$OUTPUT", Path.Combine(request.Output, "draft-output"), StringComparison.Ordinal);
                        if (action.Id == "SourceFolder" && (Field(window, "projectSession") != null || !Trust.Inside(Trust.PathCheck(value), request.Output)))
                            throw new IOException("Typed source-path regression requires a fresh session and a path inside its owned case output.");
                        text.Text = value; if (action.Id is "OutputPath" or "OutputFolder" or "SourceFolder") text.RaiseEvent(new RoutedEventArgs(UIElement.LostFocusEvent, text)); break;
                    case "select":
                        if (Find(root, action.Id!) is not ComboBox combo) throw new IOException("Expected actual combo control.");
                        if (action.Id == "ProjectNavigator" && !Navigation.Contains(action.Value!)) throw new IOException("Navigation page could invoke an operation/preview.");
                        object[] choices = combo.Items.Cast<object>().Where(item => string.Equals(item is ComboBoxItem entry ? entry.Content?.ToString() : item.ToString(), action.Value, StringComparison.Ordinal)).ToArray();
                        if (choices.Length != 1) throw new IOException("Missing/ambiguous declared combo choice."); combo.SelectedItem = choices[0]; break;
                    case "next-until":
                        for (int i = 0; State(window).GetProperty("currentStep").GetString() != action.Value; i++) { if (i >= 10) throw new IOException("Navigation did not reach its declared step."); string prior = State(window).GetProperty("currentStep").GetString()!; Click(window, root, "Next"); await Settle(); if (State(window).GetProperty("currentStep").GetString() == prior) throw new IOException("Actual navigation refused: " + prior); } break;
                    case "remember": remembered = State(window).Clone(); break;
                    case "assert-unchanged":
                        if (remembered == null || action.ComparePaths is not { Length: > 0 }) throw new IOException("Explicit remembered paths required.");
                        foreach (string path in action.ComparePaths) if (!Same(At(remembered.Value, path), At(State(window), path))) throw new IOException("Draft/state changed: " + path); break;
                    case "assert-output-names":
                        var outputPaths = State(window).GetProperty("authoring").GetProperty("outputPaths");
                        if (action.Expect is not { Count: > 0 }) throw new IOException("Declared output filenames are required.");
                        foreach (var expected in action.Expect)
                        {
                            string actual = outputPaths.GetProperty(expected.Key).GetString()!;
                            if (!Trust.Inside(Trust.PathCheck(actual), request.Output) || Path.GetFileName(actual) != expected.Value.GetString()) throw new IOException("Resolved owned output filename/path differs: " + expected.Key);
                        }
                        break;
                    case "assert": Assert(window, root, action); break;
                    case "assert-output-summary":
                        if (Find(root, "SourceOutputSummary") is not TextBlock summary || summary.Text != action.Value)
                            throw new IOException("Actual visible source output summary differs from its declared complete target list.");
                        break;
                    case "capture":
                        string captureName = action.Id!; foreach (var dp in inherited) root.SetValue(dp, window.GetValue(dp));
                        double width = action.Value == "minimum" ? window.MinWidth : Math.Max(window.MinWidth, 1400), height = action.Value == "minimum" ? window.MinHeight : Math.Max(window.MinHeight, 950);
                        await Settle(); var capture = await VisualEvidence.Capture(root, window, width, height, request.Output, captureName, token, suppressed);
                        suppressed.RequireWindow(window); captures++; events.Add(new { action = "capture", capture, state = State(window), startup = suppressed.CaseEvidence }); break;
                }
                await Settle(); events.Add(new { action.Kind, action.Id, state = State(window), startup = suppressed.CaseEvidence });
            }
            await DrainPreview(window, token); suppressed.RequireWindow(window);
            if (DispatcherFailure != null || sourceInitialized) throw new IOException("Dispatcher/native-source contract failed.", DispatcherFailure);
            Json.Write(Path.Combine(request.Output, "case-result.json"), new { status = "DeclaredAssertionsPassed", spec.Id, captures, events, startup = suppressed.CaseEvidence, controlledLoadedEvent = true, detachedActualContent = true, inheritedProperties = resolvedInheritance.Select(pair => new { property = pair.Key.Name, resolvedValueBeforeDetach = pair.Value?.ToString() }), sourceInitialized, window.IsVisible, window.WindowState, window.ActualWidth, window.ActualHeight, normalProductCloseProof = false, limitations = Limitations });
            return 0;
        }
        catch (Exception error) { Json.Write(Path.Combine(request.Output, "case-failure.json"), new { status = "FailedOrIncomplete", spec.Id, error = error.ToString(), captures, events, sourceInitialized, normalProductCloseProof = false, limitations = Limitations }); return 3; }
        finally
        {
            using var cleanupDeadline = new CancellationTokenSource(TimeSpan.FromSeconds(5));
            try { await DrainPreview(window, cleanupDeadline.Token); suppressed.RequireWindow(window); Json.Write(Path.Combine(request.Output, "owned-tasks-cleanup.json"), new { status = "OwnedPreviewActivityTasksQuiescent", productOnClosingExercised = false, productStatePersistence = "NotExercised" }); }
            catch (Exception error) { Json.Write(Path.Combine(request.Output, "owned-tasks-cleanup.json"), new { status = "Incomplete", error = error.ToString(), retained = request.Output, productOnClosingExercised = false }); throw; }
        }
        async Task Settle()
        {
            suppressed.RequireWindow(window);
            for (int i = 0; i < 4; i++) { token.ThrowIfCancellationRequested(); await Dispatcher.Yield(DispatcherPriority.ApplicationIdle); suppressed.RequireWindow(window); if (Field(window, "scanning") is not true) break; }
            var clock = System.Diagnostics.Stopwatch.StartNew();
            while (Field(window, "scanning") is true) { if (clock.Elapsed.TotalSeconds > 10) throw new TimeoutException("Observable source scanning did not settle."); await Task.Delay(20, token); await Dispatcher.Yield(DispatcherPriority.ApplicationIdle); suppressed.RequireWindow(window); }
            suppressed.RequireWindow(window);
        }
    }
    static void Click(Window window, FrameworkElement root, string id)
    {
        if (id == "TemplateOpen" && Field(window, "projectSession") != null) throw new IOException("Template navigation could show a dirty dialog; only a fresh case is permitted.");
        if (id == "Next" && Property(window, "CurrentStep")?.ToString() == "OutputReview") throw new IOException("Final Next would build; refused.");
        if (Find(root, id) is not Button button || !button.IsEnabled || button.Visibility != Visibility.Visible) throw new IOException("Declared button is unavailable.");
        button.RaiseEvent(new RoutedEventArgs(ButtonBase.ClickEvent, button));
    }
    static void Assert(Window window, FrameworkElement root, ActionSpec action)
    {
        foreach (string id in action.Present ?? []) if (!VisualEvidence.Nodes(root).Any(n => AutomationProperties.GetAutomationId(n) == id && VisualEvidence.Visible(n, root))) throw new IOException("Expected visible owned control: " + id);
        foreach (string id in action.Absent ?? []) if (VisualEvidence.Nodes(root).Any(n => AutomationProperties.GetAutomationId(n) == id && VisualEvidence.Visible(n, root))) throw new IOException("Unexpected visible owned control: " + id);
        var state = State(window); foreach (var pair in action.Expect ?? []) if (!Same(At(state, pair.Key), pair.Value)) throw new IOException("State assertion failed: " + pair.Key + "; actual=" + At(state, pair.Key));
    }
    internal static DependencyObject Find(FrameworkElement root, string id)
    {
        var matches = VisualEvidence.Nodes(root).Where(n => AutomationProperties.GetAutomationId(n) == id).ToArray();
        if (matches.Length != 1) throw new IOException("Missing/duplicate actual AutomationId: " + id); return matches[0];
    }
    static bool Same(JsonElement left, JsonElement right) => JsonNode.DeepEquals(JsonNode.Parse(left.GetRawText()), JsonNode.Parse(right.GetRawText()));
    static void AssertHome(FrameworkElement root)
    {
        string[] expected = ["WorkflowSetup", "WorkflowMakePortable", "WorkflowPackageAlreadyPortable"];
        foreach (string id in expected) if (Find(root, id) is not Button card || !VisualEvidence.Visible(card, root)) throw new IOException("Actual Home card is missing.");
        foreach (var button in VisualEvidence.Nodes(root).OfType<Button>().Where(button => VisualEvidence.Visible(button, root)))
        {
            string id = AutomationProperties.GetAutomationId(button), caption = button.Content as string ?? "";
            if (!expected.Contains(id) && id is not ("Home" or "Cancel") && caption is not ("Open Project…" or "Save Project" or "Save As…")) throw new IOException("Unexpected Home navigation/legacy format button: " + id + "/" + caption);
        }
    }
    static JsonElement At(JsonElement state, string pointer)
    {
        if (!pointer.StartsWith('/')) throw new IOException("Assertions use JSON pointer paths.");
        foreach (string segment in pointer[1..].Split('/')) { string name = segment.Replace("~1", "/", StringComparison.Ordinal).Replace("~0", "~", StringComparison.Ordinal); state = state.ValueKind == JsonValueKind.Array ? state[int.Parse(name, System.Globalization.CultureInfo.InvariantCulture)] : state.GetProperty(name); } return state;
    }
    static JsonElement State(Window window)
    {
        object authoring = Property(window, "Authoring")!; string[] Names(object? values) => values is IEnumerable list ? list.Cast<object>().Select(v => v.ToString()!).ToArray() : [];
        object? session = Field(window, "projectSession"), project = session?.GetType().GetProperty("Project")?.GetValue(session);
        string? projectJson = project?.GetType().GetMethod("ToJson", Type.EmptyTypes)?.Invoke(project, null) as string;
        return JsonSerializer.SerializeToElement(new { targets = Names(authoring.GetType().GetProperty("Targets")!.GetValue(authoring)), execution = authoring.GetType().GetProperty("PortableExecutionKind")!.GetValue(authoring)?.ToString(), complexity = authoring.GetType().GetProperty("Complexity")!.GetValue(authoring)?.ToString(), currentStep = Property(window, "CurrentStep")?.ToString(), activeSteps = Names(Property(window, "ActiveSteps")), intent = Property(window, "CurrentIntent")?.ToString(), views = new { home = Field(window, "showingHome"), template = Field(window, "templateOpen"), audit = Field(window, "auditPanelOpen"), test = Field(window, "testPanelOpen"), config = Field(window, "configOpen"), sourceToolsPage = Field(window, "sourceToolsPage") }, source = Field(window, "source"), authoring, project = projectJson == null ? (JsonElement?)null : JsonDocument.Parse(projectJson).RootElement.Clone(), hasUnsavedChanges = session?.GetType().GetProperty("HasUnsavedChanges")?.GetValue(session) }, Json.Options);
    }
    static object? Field(Window window, string name) => (window.GetType().GetField(name, Private) ?? throw new MissingFieldException(name)).GetValue(window);
    static object? Property(Window window, string name) => window.GetType().GetProperty(name, Private)?.GetValue(window);
    static void SetField(Window window, string name, object value) => (window.GetType().GetField(name, Private) ?? throw new MissingFieldException(name)).SetValue(window, value);
    static object? Invoke(Window window, string name, params object[] values)
    {
        if (name is not ("AcceptSourceAsync" or "RestoreSessionViews" or "Render" or "OpenTestPanel" or "CommitProfileViews" or "CommitOutputChoices")) throw new IOException("Reflection outside declared existing adapters.");
        bool acceptsSource = name == "AcceptSourceAsync";
        if (values == null || values.Length != (acceptsSource ? 1 : 0) || acceptsSource && values[0] is not string)
            throw new IOException("Arguments do not match the declared existing adapter.");
        var target = window.GetType();
        if (target.FullName != "AppWrap.Gui.MainWindow") throw new IOException("Unexpected existing adapter declaring type.");
        Type[] parameterTypes = acceptsSource ? [typeof(string)] : Type.EmptyTypes;
        var method = target.GetMethod(name, Private | BindingFlags.DeclaredOnly, binder: null, types: parameterTypes, modifiers: null)
            ?? throw new MissingMethodException(name);
        if (method.DeclaringType != target || method.IsGenericMethod || method.ReturnType != (acceptsSource ? typeof(Task<bool>) : typeof(void)))
            throw new IOException("Existing adapter signature differs from the declared contract.");
        return method.Invoke(window, values);
    }
    static async Task DrainPreview(Window window, CancellationToken token)
    {
        // Existing owned preview cancellation/tasks only; no Close/dialog/dirty-flag manipulation.
        if (Field(window, "brandingPreviewCancellation") is CancellationTokenSource cancel) cancel.Cancel();
        if (Field(window, "brandingPreviewTasks") is IEnumerable<Task> tasks) await Task.WhenAll(tasks.ToArray()).WaitAsync(token);
        if (Field(window, "activityLogTail") is Task activity) await activity.WaitAsync(token);
    }
    static void ValidateSourceProjects(string source, string fixtures)
    { Trust.PathCheck(source); if (!Directory.Exists(source)) throw new IOException("Explicit fixture source is missing."); string conventional = Path.Combine(source, "appwrap.project.json"); if (File.Exists(conventional)) ValidateProjectFile(conventional, fixtures); }
    static void ValidateProjectFile(string path, string fixtures)
    {
        using var model = JsonDocument.Parse(Trust.ReadBytes(path, 2 * 1024 * 1024));
        Visit(model.RootElement, "");
        void Visit(JsonElement node, string property)
        {
            if (node.ValueKind == JsonValueKind.Object) { foreach (var entry in node.EnumerateObject()) Visit(entry.Value, entry.Name); return; }
            if (node.ValueKind == JsonValueKind.Array) { foreach (var entry in node.EnumerateArray()) Visit(entry, property); return; }
            if (node.ValueKind == JsonValueKind.String && Path.IsPathRooted(node.GetString()!)) throw new IOException("External absolute filesystem text is not permitted in imported fixture models.");
            if (node.ValueKind != JsonValueKind.String || !(property.Contains("Path", StringComparison.OrdinalIgnoreCase) || property.EndsWith("Folder", StringComparison.OrdinalIgnoreCase) || property.EndsWith("Root", StringComparison.OrdinalIgnoreCase))) return;
            string value = node.GetString()!; if (value.Length == 0) return;
            if (Path.IsPathRooted(value) || value.Split('/', '\\').Any(p => p == "..")) throw new IOException("Fixture project contains an external/escaping filesystem reference.");
            string full = Trust.PathCheck(Path.GetFullPath(Path.Combine(Path.GetDirectoryName(path)!, value))); if (!Trust.Inside(full, fixtures)) throw new IOException("Fixture project filesystem reference escaped closure.");
        }
    }
}
