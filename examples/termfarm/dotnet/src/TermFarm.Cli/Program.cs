using System.Text;
using Microsoft.Extensions.DependencyInjection;
using Microsoft.Extensions.Hosting;
using Microsoft.Extensions.Logging;
using TermFarm.Cli;
using TermFarm.Client;
using Termina.Hosting;

if (TermFarmCliOptions.IsHelpRequested(args))
{
    Console.WriteLine(TermFarmCliOptions.UsageText);
    return;
}

Console.OutputEncoding = Encoding.UTF8;

TermFarmCliOptions options = TermFarmCliOptions.Parse(args);
TermFarmCatalog catalog = TermFarmCatalog.LoadDefault();

HostApplicationBuilder builder = Host.CreateApplicationBuilder(args);

// Suppress default console logging so log output never bleeds into the TUI buffer.
builder.Logging.SetMinimumLevel(LogLevel.Warning);

builder.Services.AddSingleton(options);
builder.Services.AddSingleton(catalog);
builder.Services.AddSingleton(TimeProvider.System);
builder.Services.AddSingleton<TermFarmSessionController>();

builder.Services.AddTermina("/", termina =>
{
    termina.RegisterRoute<TermFarmTuiPage, TermFarmTuiViewModel>("/");
});

using IHost host = builder.Build();
await host.RunAsync();
