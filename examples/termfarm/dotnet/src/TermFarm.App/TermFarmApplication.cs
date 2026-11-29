using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Markup;
using Microsoft.UI.Xaml.XamlTypeInfo;

namespace TermFarm.App;

public sealed class TermFarmApplication : Application, IXamlMetadataProvider
{
    private readonly XamlControlsXamlMetaDataProvider _metadataProvider = new();
    private Window? _window;

    public TermFarmApplication()
    {
        RequestedTheme = ApplicationTheme.Dark;
        UnhandledException += (_, e) =>
        {
            string logPath = Path.Combine(Path.GetTempPath(), "opencode", "termfarm-unhandled.log");
            Directory.CreateDirectory(Path.GetDirectoryName(logPath)!);
            File.AppendAllText(logPath, $"[{DateTimeOffset.Now:O}] {e.Message}\n{e.Exception}\n");
        };
    }

    protected override void OnLaunched(LaunchActivatedEventArgs args)
    {
        XamlControlsXamlMetaDataProvider.Initialize();
        Resources.MergedDictionaries.Add(new XamlControlsResources());

        _window = new MainWindow();
        _window.Activate();
    }

    public IXamlType GetXamlType(Type type) => _metadataProvider.GetXamlType(type);

    public IXamlType GetXamlType(string fullName) => _metadataProvider.GetXamlType(fullName);

    public XmlnsDefinition[] GetXmlnsDefinitions() => _metadataProvider.GetXmlnsDefinitions();
}
