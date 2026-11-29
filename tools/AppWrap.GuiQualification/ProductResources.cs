using System.Reflection;
using System.Security.Cryptography;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Media;

namespace AppWrap.GuiQualification;
internal static class ProductResources
{
    // Fixed assembly-qualified component URIs, matching actual product generated InitializeComponent.
    static readonly string[] Components = ["/AppWrap;component/app.xaml", "/AppWrap;component/mainwindow.xaml", "/AppWrap;component/assets/appwrap.ico"];
    public static void Preflight(Assembly target, string output)
    {
        Assembly? entry = Assembly.GetEntryAssembly(); Assembly? resourceDefault = Application.ResourceAssembly;
        if (target.GetName().Name != "AppWrap" || entry == null || resourceDefault == null || !ReferenceEquals(resourceDefault, entry)) throw new IOException("Unexpected immutable WPF resource default; no setter/reset/fallback is allowed.");
        var exact = AppDomain.CurrentDomain.GetAssemblies().Where(a => a.GetName().Name == "AppWrap").ToArray();
        if (exact.Length != 1 || !ReferenceEquals(exact[0], target)) throw new IOException("Product component identity is ambiguous.");
        var resources = new List<object>();
        foreach (string component in Components)
        {
            var info = Application.GetResourceStream(new Uri(component, UriKind.Relative)) ?? throw new IOException("Explicit product component resource is missing: " + component);
            using var stream = info.Stream; using var bytes = new MemoryStream(); var buffer = new byte[8192];
            while (true) { int count = stream.Read(buffer, 0, buffer.Length); if (count == 0) break; if (bytes.Length + count > 4 * 1024 * 1024) throw new IOException("Product component resource budget exceeded."); bytes.Write(buffer, 0, count); }
            if (bytes.Length == 0) throw new IOException("Empty product resource.");
            resources.Add(new { component, bytes = bytes.Length, sha256 = Convert.ToHexString(SHA256.HashData(bytes.ToArray())), info.ContentType });
        }
        Json.Write(Path.Combine(output, "resource-preflight.json"), new { status = "ExplicitProductComponentsPresent", target = target.FullName, target.Location, entryAssembly = entry.FullName, resourceAssemblyDefault = resourceDefault.FullName, resourceAssemblyChanged = false, resources, generatedUriEvidence = "App.g.cs54/57 and MainWindow.g.cs206/209 use explicit AppWrap;component URIs" });
    }
    public static void AssertActual(Application app, string output)
    {
        var resources = new List<object>();
        foreach (string key in new[] { "Text", "Canvas", "AccentText", "InputSurface", "Border" })
        {
            if (!app.Resources.Contains(key) || app.Resources[key] is not SolidColorBrush brush) throw new IOException("Actual initialized product brush is missing: " + key);
            resources.Add(new { key, type = brush.GetType().FullName, value = brush.Color.ToString() });
        }
        foreach (Type type in new[] { typeof(TextBlock), typeof(Control), typeof(Button), typeof(TextBox), typeof(ComboBox), typeof(CheckBox), typeof(RadioButton) })
        {
            if (!app.Resources.Contains(type) || app.Resources[type] is not Style style || style.TargetType != type) throw new IOException("Actual initialized product implicit style is missing: " + type.Name);
            resources.Add(new { key = type.FullName, type = style.GetType().FullName, targetType = style.TargetType.FullName });
        }
        Json.Write(Path.Combine(output, "actual-product-resources.json"), new { status = "InheritedProductInitializeComponentResourcesPresent", replacementDictionaries = false, resourceAssemblyChanged = false, resources });
    }
}
