namespace TermFarm2.Client;

/// <summary>
/// Host-side session settings.
/// </summary>
/// <param name="InProcessGuest">
/// Run the live session's C# game logic in-process on the .NET runtime instead of the sandboxed
/// <c>termfarm2_logic.wasm</c>, so breakpoints in <c>gamelogic/logic</c> are hit. Debugging only:
/// no fuel or memory limits, and the code that runs is the current source, not the artifact named by
/// the recorded <c>LoadLogic</c> digest.
/// </param>
public sealed record TermFarm2SessionOptions(bool InProcessGuest = false);
