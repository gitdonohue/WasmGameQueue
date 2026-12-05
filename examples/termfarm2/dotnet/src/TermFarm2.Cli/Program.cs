using System.Text;
using Microsoft.Extensions.DependencyInjection;
using Microsoft.Extensions.Hosting;
using Microsoft.Extensions.Logging;
using TermFarm2.Cli;
using TermFarm2.Client;
using Termina.Hosting;

if (TermFarm2CliOptions.IsHelpRequested(args))
{
    Console.WriteLine(TermFarm2CliOptions.UsageText);
    return;
}

Console.OutputEncoding = Encoding.UTF8;

TermFarm2CliOptions options = TermFarm2CliOptions.Parse(args);
TermFarm2Catalog catalog = TermFarm2Catalog.LoadDefault();

HostApplicationBuilder builder = Host.CreateApplicationBuilder(args);

// Suppress default console logging so log output never bleeds into the TUI buffer.
builder.Logging.SetMinimumLevel(LogLevel.Warning);

builder.Services.AddSingleton(options);
builder.Services.AddSingleton(catalog);
builder.Services.AddSingleton(new TermFarm2SessionOptions(InProcessGuest: options.InProcessGuest));
builder.Services.AddSingleton(TimeProvider.System);
builder.Services.AddSingleton<TermFarm2SessionController>();

builder.Services.AddTermina("/", termina =>
{
    termina.RegisterRoute<TermFarm2TuiPage, TermFarm2TuiViewModel>("/");
});

using IHost host = builder.Build();
await host.RunAsync();
