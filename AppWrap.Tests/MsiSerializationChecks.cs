using System.Reflection;
using AppWrap.Build.Pipeline;
using AppWrap.Core;

/// <summary>Original pure command-text fixtures; never starts Windows Installer or Sandboxie.</summary>
internal static class MsiSerializationChecks
{
    internal static void Run(Action<string, bool> check)
    {
        const string start = @"C:\Program Files\Sandboxie-Plus\Start.exe", box = "AW_0123456789abcdef0123456789abc";
        string msi = Path.Combine(Environment.SystemDirectory, "msiexec.exe");
        const string source = @"C:\owned package\input.msi";
        var method = typeof(SandboxieProvider).GetMethod("SerializeOrdinaryStartLaunch", BindingFlags.NonPublic | BindingFlags.Static)!;
        string WithDirectory(string executable, string[] arguments, string? directory) => (string)method.Invoke(null, [start, box, executable, arguments, directory])!;
        string Text(string executable, params string[] arguments) => WithDirectory(executable, arguments, null);
        string Expected(string executable, string tail) => "/box:" + box + " /wait \"" + executable + "\" " + tail;
        bool Refused(string executable, params string[] arguments)
        {
            try { _ = Text(executable, arguments); return false; }
            catch (TargetInvocationException error) when (error.InnerException is UserInputException) { return true; }
        }
        check("MSI default installation uses literal option atoms and quoted source", Text(msi, "/i", source, "/qn", "/norestart")
            == Expected(msi, "/i \"" + source + "\" /qn /norestart"));
        check("MSI command preserves case and accepted logging modifiers", Text(msi, "/I", source, "/L*V", @"C:\owned logs\install.log", "/qb!+")
            == Expected(msi, "/I \"" + source + "\" /L*V \"C:\\owned logs\\install.log\" /qb!+"));
        var arguments = new[] { "/i", source, "NAME=Acme Widgets", "COUNT=42", "EMPTY=", "UNICODE=日本語", "TOKEN=a=b", @"TARGETDIR=C:\Owned Data\", "COMPANYNAME=Acme \"Widgets\"" };
        check("MSI Advanced values use MSI value quotes rather than whole-atom CRT escaping", Text(msi, arguments)
            == Expected(msi, "/i \"" + source + "\" NAME=\"Acme Widgets\" COUNT=\"42\" EMPTY=\"\" UNICODE=\"日本語\" TOKEN=\"a=b\" TARGETDIR=\"C:\\Owned Data\\\" COMPANYNAME=\"Acme \"\"Widgets\"\"\""));
        check("MSI property spelling is retained without dequoting supplied logical values", Text(msi, "/i", source, "Mixed.Name=\"literal\"")
            == Expected(msi, "/i \"" + source + "\" Mixed.Name=\"\"\"literal\"\"\""));
        check("MSI other operands retain bounded Windows operand quoting", Text(msi, "/i", source, "", @"C:\Transforms Folder\custom.mst")
            == Expected(msi, "/i \"" + source + "\" \"\" \"C:\\Transforms Folder\\custom.mst\""));
        check("invalid property identifiers are ordinary quoted operands", Text(msi, "/i", source, "9BAD=value")
            == Expected(msi, "/i \"" + source + "\" \"9BAD=value\""));
        check("invalid switch atoms never become raw command fragments", Text(msi, "/i", source, "/q n")
            == Expected(msi, "/i \"" + source + "\" \"/q n\""));
        foreach (var invalid in new[] { Array.Empty<string>(), new[] { "/i" }, new[] { "/x", source }, new[] { "/i", "relative.msi" },
            new[] { "/i", @"\\server\share\input.msi" }, new[] { "/i", @"C:\owned\input.exe" }, new[] { "/i", "C:\\owned\\bad\"name.msi" },
            new[] { "/i", @"C:\owned\input.msi:stream.msi" }, new[] { "/i", source, "NAME=line\nbreak" } })
            check("selected MSI installation rejects malformed vectors before launch", Refused(msi, invalid));
        foreach (string ordinary in new[] { @"C:\owned\inno.exe", @"C:\owned\nsis.exe", @"C:\owned\msiexec.exe", "msiexec.exe" })
            check("noncanonical MSI and other installer targets retain original whole-atom output", Text(ordinary, "/i", source, "/qn", "VALUE=x y")
                == Expected(ordinary, "\"/i\" \"" + source + "\" \"/qn\" \"VALUE=x y\""));
        const string safe = "SAFE=";
        string baseTail = "\"" + msi + "\" /i \"" + source + "\" SAFE=\"\"";
        string nativePrefix = "\"" + start + "\" /env:00000000_SANDBOXIE_CURRENT_DIRECTORY=\"" + Path.GetDirectoryName(start)
            + "\" /env:=Refresh /wait /elevate /box:" + box + " ";
        int capacity = 16384 - nativePrefix.Length - baseTail.Length - 1;
        check("MSI final reconstruction accepts its exact existing aggregate boundary", Text(msi, "/i", source, safe + new string('x', capacity)).Length > 0);
        check("MSI final reconstruction refuses one unit beyond the existing bound", Refused(msi, "/i", source, safe + new string('x', capacity + 1)));
        check("ordinary null directory retains the original Start directory reconstruction", Text(msi, "/i", source)
            == WithDirectory(msi, ["/i", source], Path.GetDirectoryName(start)));
        check("ordinary explicit payload directory preserves typed MSI command text", WithDirectory(msi, ["/i", source, "NAME=Acme Widgets"], @"C:\owned payload")
            == Text(msi, "/i", source, "NAME=Acme Widgets"));
        bool DirectoryRefused(string directory, params string[] selectedArguments)
        {
            try { _ = WithDirectory(msi, selectedArguments.Length == 0 ? ["/i", source] : selectedArguments, directory); return false; }
            catch (TargetInvocationException error) when (error.InnerException is UserInputException) { return true; }
        }
        check("ordinary explicit directory participates in Start reconstruction bounds", DirectoryRefused(@"C:\" + new string('x', 1017)));
        check("ordinary directory accepts its exact native path boundary", !DirectoryRefused(@"C:\" + new string('x', 1016)));
        check("ordinary longer directory cannot bypass the aggregate command bound",
            DirectoryRefused(Path.GetDirectoryName(start)! + @"\payload-directory", "/i", source, safe + new string('x', capacity)));
        // These are source/grammar fixtures. Actual owned MSI installation remains a separate runtime gate.
    }
}
