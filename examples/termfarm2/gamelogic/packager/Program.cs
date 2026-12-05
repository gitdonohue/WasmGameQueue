using TermFarm2.Data;
using WasmGameQueue.Packager;

return ArtifactPackager.Run(args, new GameCatalog(
    TermFarm2StaticData.GameId,
    "termfarm2_logic.wasm",
    TermFarm2StaticData.BuildBootstrapPacks(),
    TermFarm2StaticData.BuildLiveOpsOverlays()));
