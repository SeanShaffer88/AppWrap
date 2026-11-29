using System.Diagnostics;
using System.Reflection;
using System.Windows;
using System.Windows.Threading;

namespace AppWrap.GuiQualification;
internal sealed class StartupSuppression
{
    readonly Type product;
    readonly DispatcherOperation operation;
    readonly object proof;
    public Application Application { get; }
    StartupSuppression(Type type, Application application, DispatcherOperation captured, object evidence) { product = type; Application = application; operation = captured; proof = evidence; }
    static object Pin(Assembly assembly) => new { fullName = assembly.FullName, path = Trust.PathCheck(assembly.Location), sha256 = Trust.Hash(Trust.ReadBytes(assembly.Location, 32 * 1024 * 1024)) };
    public static StartupSuppression Create(Assembly target, string output)
    {
        var dispatcher = Dispatcher.CurrentDispatcher; int thread = Environment.CurrentManagedThreadId;
        if (Thread.CurrentThread.GetApartmentState() != ApartmentState.STA || System.Windows.Application.Current != null) throw new IOException("Fresh STA/Application required.");
        Type product = target.GetType("AppWrap.Gui.App", true)!;
        var ctor = product.GetConstructor(BindingFlags.Public | BindingFlags.Instance | BindingFlags.DeclaredOnly, null, Type.EmptyTypes, null) ?? throw new IOException("Pinned product constructor missing.");
        var initialize = product.GetMethod("InitializeComponent", BindingFlags.Public | BindingFlags.Instance | BindingFlags.DeclaredOnly, null, Type.EmptyTypes, null) ?? throw new IOException("Pinned InitializeComponent missing.");
        if (product.Assembly != target || !product.IsPublic || !typeof(Application).IsAssignableFrom(product) || initialize.ReturnType != typeof(void)) throw new IOException("Product shape changed.");
        var frameworkCtor = typeof(Application).GetConstructor(Type.EmptyTypes)!;
        object productPin = Pin(target), frameworkPin = Pin(typeof(Application).Assembly), dispatcherPin = Pin(typeof(Dispatcher).Assembly);
        var observations = new List<(DispatcherOperation Operation, int Thread, bool DispatcherMatch, string Priority, string Status, bool ConstructorMatch, object[] Stack)>();
        Exception? hookFailure = null; bool scope = false;
        DispatcherHookEventHandler hook = (_, args) =>
        {
            try
            {
                if (!scope) throw new IOException("Post outside constructor scope.");
                if (observations.Count >= 8) throw new IOException("Constructor posting budget exceeded.");
                var frames = new StackTrace(false).GetFrames();
                if (frames.Length > 128) throw new IOException("Constructor stack exceeds128frames.");
                bool match = frames.Any(f => f.GetMethod() is ConstructorInfo c && c.DeclaringType == typeof(Application) && c.Module == frameworkCtor.Module && c.MetadataToken == frameworkCtor.MetadataToken);
                var stack = frames.Select(f => { var m = f.GetMethod(); return (object)new { assembly = m?.DeclaringType?.Assembly.FullName, type = m?.DeclaringType?.FullName, method = m?.Name, token = m?.MetadataToken }; }).ToArray();
                observations.Add((args.Operation, Environment.CurrentManagedThreadId, ReferenceEquals(args.Operation.Dispatcher, dispatcher), args.Operation.Priority.ToString(), args.Operation.Status.ToString(), match, stack));
            }
            catch (Exception error) { hookFailure = error; }
        };
        Application app;
        dispatcher.Hooks.OperationPosted += hook;
        try { scope = true; app = (Application)(ctor.Invoke(null) ?? throw new IOException("Product construction failed.")); }
        catch (Exception error) { Json.Write(Path.Combine(output, "startup-construction-failure.json"), new { status = "IncompleteNoDispatcherPump", error = error.ToString(), scopedPostCount = observations.Count }); throw; }
        finally { scope = false; dispatcher.Hooks.OperationPosted -= hook; }
        Json.Write(Path.Combine(output, "startup-constructor-capture.json"), new { owningThreadId = thread, productIdentity = productPin, frameworkIdentity = frameworkPin, dispatcherIdentity = dispatcherPin, hookFailure = hookFailure?.ToString(), operations = observations.Select(o => new { postingThreadId = o.Thread, dispatcherIdentityMatch = o.DispatcherMatch, priority = o.Priority, status = o.Status, constructorFrameMatched = o.ConstructorMatch, constructorStack = o.Stack }) });
        if (hookFailure != null || observations.Count != 1) throw new IOException("Exact single constructor-post proof unavailable; no dispatcher drain permitted.", hookFailure);
        var item = observations[0];
        if (item.Thread != thread || !item.DispatcherMatch || item.Priority != "Send" || item.Status != "Pending" || !item.ConstructorMatch || item.Operation.Status != DispatcherOperationStatus.Pending) throw new IOException("Constructor operation identity/stack/thread/status mismatch; no drain permitted.");
        bool aborted = item.Operation.Abort();
        if (!aborted || item.Operation.Status != DispatcherOperationStatus.Aborted) throw new IOException("Exact startup operation abort failed; no drain permitted.");
        var evidence = new { startupStrategy = "ExactConstructorOperationAbort", productTypeFullName = product.FullName, productIdentity = productPin, frameworkIdentity = frameworkPin, dispatcherIdentity = dispatcherPin, constructorScopeOperationCount = observations.Count, owningThreadId = thread, postingThreadId = item.Thread, dispatcherIdentityMatch = item.DispatcherMatch, priority = item.Priority, constructorStack = item.Stack, constructorFrameMatched = item.ConstructorMatch, frameworkConstructorToken = frameworkCtor.MetadataToken, statusBeforeAbort = item.Status, abortReturned = aborted, statusAfterAbort = item.Operation.Status.ToString() };
        Json.Write(Path.Combine(output, "startup-abort-proof.json"), evidence);
        var result = new StartupSuppression(product, app, item.Operation, evidence);
        app.ShutdownMode = ShutdownMode.OnExplicitShutdown;
        result.RequireZeroWindows();
        app.DispatcherUnhandledException += (_, e) => { CaseDriver.DispatcherFailure = e.Exception; e.Handled = true; };
        ProductResources.Preflight(target, output);
        initialize.Invoke(app, null);
        ProductResources.AssertActual(app, output);
        result.RequireZeroWindows(); return result;
    }
    public void DrainStartup(string output)
    {
        RequireZeroWindows(); var frame = new DispatcherFrame(); bool sentinel = false, timedOut = false;
        var timer = new DispatcherTimer(DispatcherPriority.Send, Application.Dispatcher) { Interval = TimeSpan.FromSeconds(5) };
        EventHandler expired = (_, _) => { timedOut = true; frame.Continue = false; };
        timer.Tick += expired; timer.Start();
        Application.Dispatcher.BeginInvoke(DispatcherPriority.Background, new Action(() => { sentinel = true; frame.Continue = false; }));
        try { Dispatcher.PushFrame(frame); } finally { timer.Stop(); timer.Tick -= expired; }
        if (timedOut || !sentinel) throw new TimeoutException("Framework startup sentinel exceeded5seconds.");
        RequireZeroWindows();
        string resources = Path.Combine(output, "actual-product-resources.json");
        Json.Write(Path.Combine(output, "startup-checkpoint.json"), new { status = "SuppressedStartupCheckpointPassed", startupStrategy = "ExactConstructorOperationAbort", proof, statusAtPreWindowCheckpoint = operation.Status.ToString(), startupUri = Application.StartupUri?.ToString(), preWindowCount = Application.Windows.Count, preMainWindow = Application.MainWindow?.GetType().FullName, nativePresentationSourceCount = PresentationSource.CurrentSources.Cast<PresentationSource>().Count(), sentinelCompleted = sentinel, initializedResourceEvidencePath = "actual-product-resources.json", initializedResourceEvidenceSha256 = Trust.Hash(Trust.ReadBytes(resources, 1024 * 1024)), productOnStartup = "NotExercised; exact constructor operation aborted through public API" });
    }
    void RequireZeroWindows()
    {
        if (!ReferenceEquals(System.Windows.Application.Current, Application) || Application.GetType() != product || Application.ShutdownMode != ShutdownMode.OnExplicitShutdown || operation.Status != DispatcherOperationStatus.Aborted || Application.StartupUri != null || Application.MainWindow != null || Application.Windows.Count != 0 || CaseDriver.DispatcherFailure != null || PresentationSource.CurrentSources.Cast<PresentationSource>().Any()) throw new IOException("Exact App/aborted-startup/zero-window invariant failed.", CaseDriver.DispatcherFailure);
    }
    public object CaseEvidence => new { status = operation.Status.ToString(), windowCount = Application.Windows.Count, nativePresentationSourceCount = PresentationSource.CurrentSources.Cast<PresentationSource>().Count(), runtimeType = Application.GetType().FullName };
    public void RequireWindow(Window expected)
    {
        if (!ReferenceEquals(System.Windows.Application.Current, Application) || Application.GetType() != product || operation.Status != DispatcherOperationStatus.Aborted || Application.StartupUri != null || !ReferenceEquals(Application.MainWindow, expected) || Application.Windows.Count != 1 || !ReferenceEquals(Application.Windows[0], expected) || expected.IsVisible || PresentationSource.FromVisual(expected) != null || PresentationSource.CurrentSources.Cast<PresentationSource>().Any() || CaseDriver.DispatcherFailure != null) throw new IOException("Controlled case acquired unexpected startup/window/native-source state.", CaseDriver.DispatcherFailure);
    }
    public static bool ValidateProof(System.Text.Json.JsonElement checkpoint, string candidate, string output)
    {
        var p = checkpoint.GetProperty("proof");
        bool PinMatches(System.Text.Json.JsonElement pin, Assembly assembly) => pin.GetProperty("fullName").GetString() == assembly.FullName && pin.GetProperty("path").GetString() == assembly.Location && pin.GetProperty("sha256").GetString() == Trust.Hash(Trust.ReadBytes(assembly.Location, 32 * 1024 * 1024));
        string productPath = Path.Combine(candidate, "AppWrap.dll"); var product = p.GetProperty("productIdentity");
        var stack = p.GetProperty("constructorStack").EnumerateArray().ToArray();
        return checkpoint.GetProperty("status").GetString() == "SuppressedStartupCheckpointPassed" && checkpoint.GetProperty("startupStrategy").GetString() == "ExactConstructorOperationAbort" && p.GetProperty("startupStrategy").GetString() == "ExactConstructorOperationAbort" && p.GetProperty("productTypeFullName").GetString() == "AppWrap.Gui.App" && product.GetProperty("path").GetString() == productPath && product.GetProperty("sha256").GetString() == Trust.Hash(Trust.ReadBytes(productPath,32*1024*1024)) && product.GetProperty("fullName").GetString() == AssemblyName.GetAssemblyName(productPath).FullName
            && PinMatches(p.GetProperty("frameworkIdentity"), typeof(Application).Assembly) && PinMatches(p.GetProperty("dispatcherIdentity"), typeof(Dispatcher).Assembly)
            && p.GetProperty("constructorScopeOperationCount").GetInt32() == 1 && p.GetProperty("owningThreadId").GetInt32() > 0 && p.GetProperty("owningThreadId").GetInt32() == p.GetProperty("postingThreadId").GetInt32() && p.GetProperty("dispatcherIdentityMatch").GetBoolean() && p.GetProperty("priority").GetString() == "Send" && p.GetProperty("constructorFrameMatched").GetBoolean() && p.GetProperty("frameworkConstructorToken").GetInt32() == typeof(Application).GetConstructor(Type.EmptyTypes)!.MetadataToken
            && stack.Length is > 0 and <=128 && stack.Any(f => f.GetProperty("assembly").GetString() == typeof(Application).Assembly.FullName && f.GetProperty("type").GetString() == typeof(Application).FullName && f.GetProperty("method").GetString() == ".ctor" && f.GetProperty("token").GetInt32() == typeof(Application).GetConstructor(Type.EmptyTypes)!.MetadataToken)
            && p.GetProperty("statusBeforeAbort").GetString() == "Pending" && p.GetProperty("abortReturned").GetBoolean() && p.GetProperty("statusAfterAbort").GetString() == "Aborted" && checkpoint.GetProperty("statusAtPreWindowCheckpoint").GetString() == "Aborted" && checkpoint.GetProperty("startupUri").ValueKind == System.Text.Json.JsonValueKind.Null && checkpoint.GetProperty("preMainWindow").ValueKind == System.Text.Json.JsonValueKind.Null && checkpoint.GetProperty("preWindowCount").GetInt32() == 0 && checkpoint.GetProperty("nativePresentationSourceCount").GetInt32() == 0 && checkpoint.GetProperty("sentinelCompleted").GetBoolean() && checkpoint.GetProperty("initializedResourceEvidencePath").GetString() == "actual-product-resources.json" && checkpoint.GetProperty("initializedResourceEvidenceSha256").GetString() == Trust.Hash(Trust.ReadBytes(Path.Combine(output,"actual-product-resources.json"),1024*1024));
    }
}
