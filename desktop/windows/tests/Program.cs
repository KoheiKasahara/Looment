using System.Diagnostics;
using System.IO;
using System.Text;
using System.Text.Json;
using System.Text.Json.Nodes;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Media;
using System.Windows.Media.Imaging;
using System.Windows.Threading;
using Looment.Desktop;
using Looment.NativePreview;

namespace Looment.Desktop.Tests;

internal static partial class Program
{
    [STAThread]
    private static int Main(string[] args)
    {
        if (!ProcessPrivacy.TryApply("Looment.Desktop.Tests.exe", requireInherited: false, testRejectRemoteDestination: false))
        {
            Console.Error.WriteLine("privacy_policy");
            return 2;
        }
        try
        {
            if (args.SequenceEqual(["--protocol"]))
            {
                CheckContract(new Fixtures());
                CheckFramesAsync().GetAwaiter().GetResult();
                Console.WriteLine("protocol_framing=passed");
                return 0;
            }
            CheckWelcomePreferences();
            CheckExportFileNames();
            CheckPreviewMusicLoop();
            CheckJobProgressText();
            CheckReleaseInfo();
            if (args.SequenceEqual(["--welcome-guide"]))
            {
                return RunWelcomeGuideAcceptance(new Fixtures());
            }
            if (args.SequenceEqual(["--simple-mode"]))
            {
                return RunSimpleModeAcceptance(new Fixtures());
            }
            if (args.SequenceEqual(["--about"]))
            {
                return RunAboutAcceptance(new Fixtures());
            }
            if (args.SequenceEqual(["--about-keyboard"]))
            {
                return RunAboutKeyboardAcceptance(new Fixtures());
            }
            Fixtures fixtures = new();
            CheckContract(fixtures);
            CheckNativeDialogPolicy();
            CheckFramesAsync().GetAwaiter().GetResult();
            if (args.SequenceEqual(["--host-launch-policy"]))
            {
                CheckHostLaunchPolicyAsync().GetAwaiter().GetResult();
                return 0;
            }
            if (args.SequenceEqual(["--host"]))
            {
                CheckRealHostAsync(null).GetAwaiter().GetResult();
                return 0;
            }
            if (args is ["--host-export", string encoderDirectory])
            {
                CheckRealHostAsync(Path.GetFullPath(encoderDirectory)).GetAwaiter().GetResult();
                return 0;
            }
            if (args.SequenceEqual(["--capture"]))
            {
                return RunConnectedWindow();
            }
            if (args.SequenceEqual(["--burst-split"]))
            {
                return RunConnectedWindow(checkSplit: true);
            }
            if (args is ["--native-export", string nativeEncoderDirectory])
            {
                return RunNativeExport(Path.GetFullPath(nativeEncoderDirectory));
            }
            if (args.SequenceEqual(["--candidate-scale"]))
            {
                return RunCandidateScale(fixtures);
            }
            if (args.SequenceEqual(["--candidate-host-scale"]))
            {
                return RunConnectedCandidateScale();
            }
            if (args.SequenceEqual(["--candidate-host"]))
            {
                return RunConnectedCandidatePaging();
            }
            if (args.SequenceEqual(["--keyboard"]))
            {
                return RunKeyboardAcceptance();
            }
            if (args is ["--dialogs", string dialogEncoderDirectory])
            {
                return RunDialogAcceptance(Path.GetFullPath(dialogEncoderDirectory));
            }
            if (args.SequenceEqual(["--host-recovery"]))
            {
                return RunHostRecoveryAcceptance(fixtures);
            }
            if (args.SequenceEqual(["--job-history"]))
            {
                return RunJobHistoryAcceptance();
            }
            if (args.SequenceEqual(["--local-source-locked"]))
            {
                return RunLocalSourceAcceptance(null);
            }
            if (args is ["--local-source-dialogs", string fixtureDirectory])
            {
                return RunLocalSourceAcceptance(Path.GetFullPath(fixtureDirectory));
            }
            if (args is ["--source-dialog-mode-probe", string probeDirectory])
            {
                return RunSourceDialogModeProbe(Path.GetFullPath(probeDirectory));
            }
            if (args.SequenceEqual(["--local-source-analysis-locked"]))
            {
                return RunLocalAnalysisAcceptance(null, null);
            }
            if (args is ["--local-source-analysis", string generatedDirectory, string analysisEncoderDirectory])
            {
                return RunLocalAnalysisAcceptance(Path.GetFullPath(generatedDirectory), Path.GetFullPath(analysisEncoderDirectory));
            }
            if (args.SequenceEqual(["--desktop-mode-boundary"]))
            {
                return RunModeBoundaryAcceptance();
            }
            if (args is ["--local-personal-analysis", string personalFixture, string personalEncoder])
            {
                return RunLocalAnalysisAcceptance(Path.GetFullPath(personalFixture), Path.GetFullPath(personalEncoder), personal: true);
            }
            if (args.Length != 0)
            {
                return 64;
            }
            return RunWindow(fixtures);
        }
        catch (Exception error)
        {
            Console.Error.WriteLine(error.Message);
            return 1;
        }
    }

    private static void CheckContract(Fixtures fixtures)
    {
        int count = 0;
        foreach (JsonObject example in fixtures.Cases)
        {
            JsonObject request = example["request"]!.AsObject();
            JsonObject response = example["response"]!.AsObject();
            uint id = request["id"]!.GetValue<uint>();
            string operation = request["op"]!.GetValue<string>();
            byte[] encoded = Protocol.Encode(id, operation, request["args"]!);
            Check(encoded[^1] == (byte)'\n' && JsonNode.DeepEquals(request, JsonNode.Parse(encoded)), "request roundtrip");
            byte[] raw = Encoding.UTF8.GetBytes(response.ToJsonString());
            if (response["ok"]!.GetValue<bool>())
            {
                Decode(operation, raw, id);
            }
            else
            {
                ExpectFault(() => Protocol.Decode<JsonElement>(raw, id), response["error"]!["code"]!.GetValue<string>());
            }
            count++;
        }
        Check(Protocol.PageItems == 100 && Protocol.ThumbnailBytes == 524288, "shared limits");
        Check(fixtures.Data("project_get").Deserialize<ProjectView>(Protocol.Json)?.Project.Settings is
            { SelectionStyle: "Balanced", PreferPeople: false }, "legacy selection settings use the defaults");
        Check(fixtures.Data("project_settings_selection_style").Deserialize<ProjectView>(Protocol.Json)?.Project.Settings is
            { SelectionStyle: "Variety", PreferPeople: true }, "people and selection style roundtrip");
        Check(fixtures.Data("project_settings_beat_quality").Deserialize<ProjectView>(Protocol.Json)?.Project.Settings is
            { BeatSync: true, ExportQuality: "Light" }, "beat sync and export quality roundtrip");
        Check(fixtures.Data("project_settings_enhancements").Deserialize<ProjectView>(Protocol.Json)?.Project.Settings is
            { SmartCrop: true, VideoAudioMix: true, PairPortraitPhotos: true, OpeningSlide.Theme: "PhotoBlur" },
            "visual and audio enhancements roundtrip");
        Check(fixtures.Data("project_get").Deserialize<ProjectView>(Protocol.Json)?.Project.Settings is
            { BeatSync: false, ExportQuality: "Standard", SmartCrop: false, VideoAudioMix: false, PairPortraitPhotos: false },
            "earlier settings keep defaults for enhancements");
        ProjectSettings baseSettings = fixtures.Data("project_get").Deserialize<ProjectView>(Protocol.Json)!.Project.Settings;
        ProjectSettings travelPreset = StylePresets.Apply(baseSettings, "Travel");
        Check(StylePresets.All.Count == 5 && travelPreset is { SmartCrop: true, OpeningSlide.Theme: "PhotoBlur" },
            "style presets are defined");
        PreviewItem[] variableItems =
        [
            new("slide", null, null, null, null, new TitleSlide("始まり", DurationMs: 2000, Theme: "PhotoBlur"), -1),
            new("photo", new AssetKey(1, 1), new AssetKey(1, 1), null, null, null, 0, DurationMs: 1500),
            new("photo", new AssetKey(2, 1), new AssetKey(2, 1), null, null, null, 1, DurationMs: 2500)
        ];
        Check(PreviewWindow.Durations(variableItems, 1000, null).SequenceEqual([2000.0, 1500.0, 2500.0]),
            "per-slot durations are respected in the preview");
        Check(PreviewWindow.MusicPositionAt(
            [new("a.mp3", 10_000), new("b.mp3", 10_000)],
            new MusicOptions(0, 100, true, CrossfadeMs: 2000),
            9000) is { Track: 1, PositionMs: 1000 },
            "multi-track crossfade advances into the second track earlier");
        SelectionSlot explained = fixtures.Data("plan_page_detail").Deserialize<Page<SelectionSlot>>(Protocol.Json)!.Items[0];
        Check(explained.Insight == "連写・似た写真 5 枚から1枚 ・ 手振れの少ない写真を優先 ・ 撮影場所が変わった場面 ・ この場面の候補 4 件から",
            "selection reasons are shown in plain words");
        Check(fixtures.Data("plan_page").Deserialize<Page<SelectionSlot>>(Protocol.Json)!.Items[0].Insight == "",
            "plans saved before reasons show nothing extra");
        PlanInfo previewPlan = fixtures.Data("project_get").Deserialize<ProjectView>(Protocol.Json)!.Plan!;
        Check(MainWindow.IsCurrentPreviewPlan(previewPlan, previewPlan with { }), "current preview permits photo edits");
        Check(!MainWindow.IsCurrentPreviewPlan(previewPlan, previewPlan with { Project = previewPlan.Project + 1 }),
            "another movie at the same revision cannot receive edits from this preview");
        Check(!MainWindow.IsCurrentPreviewPlan(previewPlan, previewPlan with { Revision = previewPlan.Revision + 1 }) &&
            !MainWindow.IsCurrentPreviewPlan(previewPlan, null), "stale and closed selections reject preview edits");
        var opening = new TitleSlide("始まり", DurationMs: 2000);
        PreviewItem[] previewItems =
        [
            new("slide", null, null, null, null, opening, -1),
            new("photo", new AssetKey(1, 1), new AssetKey(1, 1), null, null, null, 0),
            new("photo", new AssetKey(2, 1), new AssetKey(2, 1), null, null, null, 1)
        ];
        List<double> beatDurations = PreviewWindow.Durations(previewItems, 1000, [29, 31]);
        Check(beatDurations.Count == 3 && beatDurations[0] == 2000 && Math.Abs(beatDurations[1] - 966.667) < 0.01 &&
            Math.Abs(beatDurations.Sum() - 4000) < 0.01, "beat-aligned photo lengths in the preview");
        Check(PreviewWindow.Durations(previewItems, 1000, [29, 30]).SequenceEqual([2000.0, 1000.0, 1000.0]),
            "beat cuts that do not match the plan are ignored");
        Check(MainWindow.TryOffset("", out int? empty) && empty is null, "unknown offset retained");
        Check(MainWindow.TryOffset("-09:30", out int? negative) && negative == -570, "negative offset");
        Check(!MainWindow.TryOffset("+25:45", out _), "invalid offset rejected");
        var burstFrame = new Capture(new WireDay(2026, 1, 2), 30_615_250, null);
        Check(MainWindow.CorrectionClock(burstFrame.Millis) == "08:30:15" && MainWindow.CorrectionClock(30_600_000) == "08:30",
            "correction clock shows seconds only when present");
        Check(MainWindow.TryCorrectionMillis(" 08:30:15 ", burstFrame, out int kept) && kept == 30_615_250,
            "date-only correction keeps the stored time");
        Check(MainWindow.TryCorrectionMillis("09:05", burstFrame, out int edited) && edited == 32_700_000 &&
            MainWindow.TryCorrectionMillis("09:05:07", null, out int seconds) && seconds == 32_707_000 &&
            !MainWindow.TryCorrectionMillis("25:00", null, out _), "edited correction time");
        Check(HostProcess.TimeoutFor("apply_edits") > HostProcess.TimeoutFor("thumbnail"), "replanning gets a longer timeout");
        Check(!Labels.Error("scan_timed_out").Contains("scan_timed_out", StringComparison.Ordinal) &&
            !Labels.Error("host_job_failed").Contains("host_job_failed", StringComparison.Ordinal), "job failures have labels");
        Check(HostProcess.TimeoutFor("export_start") > HostProcess.TimeoutFor("thumbnail"), "music hashing gets a longer timeout");
        Check(HostProcess.TimeoutFor("music_inspect") > HostProcess.TimeoutFor("thumbnail"), "music duration inspect gets a longer timeout");
        Check(HostProcess.TimeoutFor("music_waveform") > HostProcess.TimeoutFor("thumbnail"), "music waveform analysis gets a longer timeout");
        Check(HostProcess.TimeoutFor("beat_cuts") > HostProcess.TimeoutFor("thumbnail"), "beat analysis gets a longer timeout");
        Check(HostProcess.TimeoutFor("export_cover") > HostProcess.TimeoutFor("thumbnail"), "cover export gets a longer timeout");
        Check(HostProcess.TimeoutFor("export_photos") > HostProcess.TimeoutFor("export_cover"), "batch photo export gets a generous timeout");
        Check(!Labels.Error("cover_requires_photo").Contains("cover_requires_photo", StringComparison.Ordinal), "cover_requires_photo has a label");
        Check(MainWindow.DefaultCoverFileName("2026 夏の旅行") == "2026 夏の旅行_cover.jpg" &&
            MainWindow.DefaultCoverFileName("   ") == "Looment_cover.jpg", "default cover filename");
        string longName = new string('旅', 118) + "🌊";
        string longCopy = TextLimits.WithSuffix(longName, " のコピー", TextLimits.ProjectName);
        string longRatio = TextLimits.WithSuffix(longName, "（縦長 9:16）", TextLimits.ProjectName);
        Check(TextLimits.Clip("abc", 5) == "abc" &&
            TextLimits.Clip(longName, TextLimits.SlideTitle) == new string('旅', 80) &&
            TextLimits.Clip(longName, 119) == new string('旅', 118) &&
            longCopy.Length <= TextLimits.ProjectName && longCopy.EndsWith(" のコピー", StringComparison.Ordinal) &&
            longRatio.Length <= TextLimits.ProjectName && longRatio.EndsWith("（縦長 9:16）", StringComparison.Ordinal) &&
            !char.IsHighSurrogate(TextLimits.Clip("ab🌊", 3)[^1]),
            "generated names and titles stay within the protocol limits");
        SavedProjectTemplate template = SavedProjectTemplate.From(
            baseSettings with { Output = "Portrait1080p", PhotoDurationMs = 1500, Transition = "Crossfade", ShowCaptureDate = true, ExportQuality = "High" },
            new SavedProjectMusic(["C:\\bgm\\a.mp3"], 1000, 80, true, 2000));
        ProjectSettings templated = template.ApplyTo(baseSettings);
        Check(templated is { Output: "Portrait1080p", PhotoDurationMs: 1500, Transition: "Crossfade", ShowCaptureDate: true, ExportQuality: "High" } &&
            templated.Name == baseSettings.Name && template.Summary().Contains("縦長 9:16", StringComparison.Ordinal) &&
            template.Summary().Contains("BGM 1曲", StringComparison.Ordinal),
            "project default template preserves name and applies presentation defaults");
        Check(new[] { "encoder_soundtrack_required", "export_music_unavailable", "export_music_changed",
            "export_music_path_unsafe", "export_music_unsupported", "export_duration_limit" }.All(code => !Labels.Error(code).Contains(code, StringComparison.Ordinal)),
            "music and duration failures have labels");
        Check(DurationFormatting.TryParseSecondsToMs("1.5", 500, 10_000, out uint parsedDur) && parsedDur == 1500 &&
            !DurationFormatting.TryParseSecondsToMs("0.3", 500, 10_000, out _) &&
            !DurationFormatting.TryParseSecondsToMs("1.25", 500, 10_000, out _), "photo duration parser");
        Check(!DurationFormatting.TryParseSecondsToMs("79228162514264337593543950335", 500, 10_000, out _) &&
            !DurationFormatting.TryParseSecondsToMs("-79228162514264337593543950335", 500, 10_000, out _),
            "out-of-range durations are rejected without overflow");
        Check(DurationFormatting.PlaybackClock(4_000) == "0:04.0" && DurationFormatting.PlaybackClock(4_560) == "0:04.5" &&
            DurationFormatting.PlaybackClock(605_000) == "10:05.0" && DurationFormatting.Clock(4_000) == "0:04",
            "preview clock always keeps the tenths digit; badge clock stays short");
        BgmCountPlan exactBgm = BgmPlanner.Calculate(96_000, 1500, 3000, 3000);
        Check(exactBgm.RecommendedCount == 60 && !exactBgm.ClampedToMax && !exactBgm.TooShortForSlides, "bgm exact count with slides");
        Check(BgmPlanner.Calculate(186_000, 1000, 3000, 3000).RecommendedCount == 180, "a whole song above 120 photos");
        Check(BgmPlanner.Calculate(600_000, 500, 0, 0).RecommendedCount == 1200, "ten minutes at half a second per photo");
        BgmCountPlan clampedBgm = BgmPlanner.Calculate(ulong.MaxValue, 500, 3000, 3000);
        Check(clampedBgm.RecommendedCount == 1188 && clampedBgm.ClampedToMax, "titles share the ten minute limit");
        Check(BgmPlanner.Calculate(600_000, 700, 0, 0).RecommendedCount == 857, "partial final photo stays within ten minutes");
        BgmCountPlan shortBgm = BgmPlanner.Calculate(4000, 1000, 3000, 3000);
        Check(shortBgm.RecommendedCount == 1 && shortBgm.TooShortForSlides, "bgm shorter than slides");
        Check(MainWindow.IsUnderKnownOneDrive(@"C:\OneDrive\albums\out.mp4", [@"c:\OneDrive\"]), "OneDrive folder");
        Check(!MainWindow.IsUnderKnownOneDrive(@"C:\OneDriveArchive\out.mp4", [null, @"C:\OneDrive"]), "OneDrive sibling");
        Check(MainWindow.PersonalFolderPath(@"""C:\写真\生成素材""") == @"C:\写真\生成素材" &&
            MainWindow.PersonalFolderPath(@"C:\写真\生成素材\") == @"C:\写真\生成素材\", "ordinary pasted folder paths");
        Check(new[] { @"\\server\share", @"\\?\C:\写真", @"C:相対", @"C:\", @"C:\写真\..\別", @"C:\写真:stream" }
            .All(path => MainWindow.PersonalFolderPath(path) is null), "non-ordinary and non-folder path syntax is refused");
        Check(!MainWindow.LocalSourceStateMatches("synthetic_only", new("privacy_gate_pending", Guid.NewGuid().ToString())) &&
            !MainWindow.LocalSourceStateMatches("personal_local", new("personal_local", "not-a-source-id")),
            "source gate cannot carry an invalid identity");
        Console.WriteLine($"protocol_fixtures={count}");
    }

    private static void Decode(string operation, byte[] raw, uint id)
    {
        switch (operation)
        {
            case "hello": Protocol.Decode<Hello>(raw, id); break;
            case "projects_page": Protocol.Decode<Page<ProjectInfo>>(raw, id); break;
            case "sources_page": Protocol.Decode<SourcePage>(raw, id); break;
            case "source_entries_page": Protocol.Decode<Page<SourceEntry>>(raw, id); break;
            case "catalog_page" or "project_candidates_page": Protocol.Decode<Page<CatalogRow>>(raw, id); break;
            case "plan_page": Protocol.Decode<Page<SelectionSlot>>(raw, id); break;
            case "notices_page": Protocol.Decode<Page<NoticeEntry>>(raw, id); break;
            case "burst_members_page": Protocol.Decode<Page<BurstMember>>(raw, id); break;
            case "thumbnail":
                ThumbnailReply image = Protocol.Decode<ThumbnailReply>(raw, id);
                Check(image.Decode(image.Asset).IsFrozen, "thumbnail decoder");
                ExpectFault(() => image.Decode(new AssetKey(52, 1)), "thumbnail_invalid");
                break;
            case "encoder_get" or "encoder_configure": Protocol.Decode<EncoderInfo>(raw, id); break;
            case "music_inspect":
                MusicInfo musicInfo = Protocol.Decode<MusicInfo>(raw, id);
                Check(musicInfo.Format == "mp3" && musicInfo.DurationMs == 92500, "music inspect response");
                break;
            case "music_waveform":
                MusicWaveform waveform = Protocol.Decode<MusicWaveform>(raw, id);
                Check(waveform.DurationMs == 92500 && waveform.Peaks.Count == 16, "music waveform response");
                break;
            case "beat_cuts":
                BeatCuts cuts = Protocol.Decode<BeatCuts>(raw, id);
                Check(cuts.PhotoFrames.Sum(frames => (long)frames) == 180 && cuts.TempoBpm == 120 && cuts.OnBeat == 5,
                    "beat cuts response");
                break;
            case "jobs_page": Protocol.Decode<JobPage>(raw, id); break;
            case "local_sources_get": Protocol.Decode<LocalSourcesState>(raw, id); break;
            case "local_source_prepare": Protocol.Decode<LocalSourceProposal>(raw, id); break;
            case "local_source_confirm": Protocol.Decode<LocalSourceResult>(raw, id); break;
            case "local_source_remove": Protocol.Decode<LocalSourceRemoved>(raw, id); break;
            case "project_delete":
                Check(Protocol.Decode<ProjectDeleted>(raw, id).Deleted, "project_delete response");
                break;
            case "export_photos":
                Check(Protocol.Decode<PhotosExportReply>(raw, id).Copied == 2, "export_photos response");
                break;
            case "export_cover":
                CoverExportReply cover = Protocol.Decode<CoverExportReply>(raw, id);
                Check(cover.Width == 1920 && cover.Height == 1080 && cover.Format == "jpeg" && cover.Bytes > 0, "export_cover response");
                break;
            case "people_prepare":
                Protocol.Decode<PeoplePreparation>(raw, id);
                break;
            case "preview_frame":
                PreviewFrameReply preview = Protocol.Decode<PreviewFrameReply>(raw, id);
                BitmapSource frame = preview.Decode(preview.Asset);
                Check(frame.IsFrozen && frame.PixelWidth == preview.Width && frame.PixelHeight == preview.Height,
                    "preview decodes at the declared dimensions");
                ExpectFault(() => (preview with { Width = preview.Width - 1 }).Decode(preview.Asset), "preview_invalid");
                ExpectFault(() => (preview with { Bytes = "/9j/4AAQSkZJRg==" }).Decode(preview.Asset), "preview_invalid");
                break;
            case "local_source_analysis_prepare":
                Check(Protocol.Decode<LocalSourceAnalysisProposal>(raw, id).EligibleCount == 3, "analysis confirmation count");
                break;
            case "local_source_analysis_confirm":
                JobInfo analysis = Protocol.Decode<JobInfo>(raw, id);
                Check(analysis.Valid && analysis.Action == "image_analysis" &&
                    !(analysis with { State = "failed" }).Retryable, "analysis job needs fresh consent");
                break;
            case "scan_start" or "export_start" or "job_get" or "job_cancel" or "job_retry":
                Protocol.Decode<JobInfo>(raw, id); break;
            default: Protocol.Decode<ProjectView>(raw, id); break;
        }
    }


    private static async Task CheckFramesAsync()
    {
        string longFrame = new('x', 9000);
        using var input = new MemoryStream(Encoding.UTF8.GetBytes(longFrame + "\r\n{}\n"));
        var reader = new FramedReader(input, 9000);
        Check((await reader.ReadAsync(default)).Length == 9000, "fragmented CRLF frame");
        Check(Encoding.UTF8.GetString(await reader.ReadAsync(default)) == "{}", "second buffered frame");
        using var oversize = new MemoryStream("12345\n"u8.ToArray());
        try
        {
            await new FramedReader(oversize, 4).ReadAsync(default);
            throw new InvalidOperationException("oversize frame accepted");
        }
        catch (HostFault fault) when (fault.Code == "protocol_error")
        {
        }
        ExpectFault(() => Protocol.Decode<Hello>([0xc3, 0x28], 1), "protocol_error");
        ExpectFault(() => Protocol.Decode<Hello>("""{"v":1,"id":2,"ok":true,"data":{"mode":"synthetic_only","can_export":false}}"""u8.ToArray(), 1), "protocol_error");
        ExpectFault(() => Protocol.Encode(1, "open_path", new { }), "invalid_command");
    }

    private static int RunWindow(Fixtures fixtures)
    {
        var app = new Application { ShutdownMode = ShutdownMode.OnExplicitShutdown };
        var fixtureHost = new FixtureHost(fixtures, pagedEntries: true);
        string tempPrefDir = Path.Combine(Path.GetTempPath(), $"LoomentRunWindowPref-{Guid.NewGuid():N}");
        Directory.CreateDirectory(tempPrefDir);
        var windowPrefs = UiPreferences.ForPath(Path.Combine(tempPrefDir, "Looment", "ui-preferences.json"));
        var window = new MainWindow(fixtureHost, syntheticTest: true, preferences: windowPrefs)
        {
            Title = "Looment — 合成通信テスト",
            ChoosePhotosExportFolder = () => @"C:\LoomentDemo\SelectedPhotos"
        };
        int status = 1;
        app.Startup += async (_, _) =>
        {
            try
            {
                window.Show();
                await UntilAsync(() => Element<Button>(window, "OpenProjectButton").IsEnabled);
                Click(window, "OpenProjectButton");
                await UntilAsync(() => Element<ListBox>(window, "CatalogList").Items.Count > 0);
                var catalog = Element<ListBox>(window, "CatalogList");
                Check(VirtualizingPanel.GetIsVirtualizing(catalog) && catalog.Items.Count <= Protocol.PageItems,
                    "bounded virtualizing catalog");
                await UntilAsync(() => Element<Button>(window, "NextCatalogButton").IsEnabled);
                Click(window, "NextCatalogButton");
                await UntilAsync(() => catalog.Items.Count == 1 &&
                    !Element<Button>(window, "NextCatalogButton").IsEnabled &&
                    Element<Button>(window, "PinButton").IsEnabled);
                Check(((PhotoCard)catalog.Items[0]).Asset?.MediaId == 6, "catalog cursor and end-of-page idle state");
                var catalogRange = Element<TextBlock>(window, "CatalogPageText");
                Check(catalogRange.Text == "3〜3件目", "detailed catalog page range after advancing");
                Click(window, "PrevCatalogButton");
                await UntilAsync(() => Element<Button>(window, "NextCatalogButton").IsEnabled);
                Check(catalogRange.Text == "1〜2件目（続きあり）", "detailed catalog page range after going back");

                var tabs = Element<TabControl>(window, "ReviewTabs");
                tabs.SelectedIndex = 1;
                await UntilAsync(() => Element<Button>(window, "SwapButton").IsEnabled);
                Check(Element<ListBox>(window, "BurstList").Items.Count == 2, "persisted-burst view DTO");
                Click(window, "SwapButton");
                await UntilAsync(() => fixtureHost.LastEdits is not null);
                JsonArray edits = fixtureHost.LastEdits!["edits"]!.AsArray();
                Check(edits.Count == 3 && edits[0]!["Media"]!["change"]!["Decision"]!.GetValue<string>() == "Exclude"
                    && edits[1]!["Media"]!["change"]!["Decision"]!.GetValue<string>() == "Include"
                    && edits[2]!["Media"]!["change"]!["Order"]!.GetValue<int>() == 0, "swap is one typed edit");
                var navigation = Element<ListBox>(window, "Navigation");

                navigation.SelectedIndex = 1;
                var sources = Element<ListBox>(window, "SourcesList");
                var entryRows = Element<ListBox>(window, "SourceEntriesList");
                var nextEntry = Element<Button>(window, "NextEntriesButton");
                var prevEntry = Element<Button>(window, "PreviousEntriesButton");
                await UntilAsync(() => nextEntry.IsEnabled && sources.Items.Count == 2);
                Click(window, "NextEntriesButton");
                await UntilAsync(() => prevEntry.IsEnabled && !nextEntry.IsEnabled);
                Check(((SourceEntry)entryRows.Items[0]).LocationId == 21, "second folder page");
                Click(window, "PreviousEntriesButton");
                await UntilAsync(() => nextEntry.IsEnabled && !prevEntry.IsEnabled);
                Check(((SourceEntry)entryRows.Items[0]).LocationId == 20, "previous returns to first folder page");
                Click(window, "NextEntriesButton");
                await UntilAsync(() => prevEntry.IsEnabled);
                sources.SelectedIndex = 1;
                await UntilAsync(() => !prevEntry.IsEnabled && nextEntry.IsEnabled);
                Check(((SourceEntry)entryRows.Items[0]).SourceId == ((SourceRow)sources.SelectedItem).SourceId,
                    "switching folders resets entry paging");

                // Exercise duration setting, video editor (slides/transition/date), and per-photo caption.
                navigation.SelectedIndex = 2;
                await UntilAsync(() => Element<Button>(window, "SaveSettingsButton").IsEnabled);
                Element<TextBox>(window, "PhotoDurationBox").Text = "1.5";
                Check(Element<TextBlock>(window, "DurationPreviewText").Text.Contains("1.5秒", StringComparison.Ordinal),
                    "settings duration preview reflects photo duration");

                navigation.SelectedIndex = 4;
                await UntilAsync(() => Element<ListBox>(window, "TimelineList").Items.Count > 0 &&
                    Element<Button>(window, "SaveCaptionButton").IsEnabled);
                var timelineViewBtn = Element<Button>(window, "TimelineViewModeButton");
                Check((string)timelineViewBtn.Content == "リスト", "timeline defaults to grid view");
                Click(window, "TimelineViewModeButton");
                Check((string)timelineViewBtn.Content == "グリッド", "timeline toggles to compact list view");
                Click(window, "TimelineViewModeButton");
                Check((string)timelineViewBtn.Content == "リスト", "timeline toggles back to grid view");

                var drawerBody = Element<FrameworkElement>(window, "TimelineSlotEditorBody");
                var captionPanel = Element<FrameworkElement>(window, "TimelineCaptionEditorPanel");
                var chapterPanel = Element<FrameworkElement>(window, "TimelineChapterEditorPanel");
                Check(drawerBody.Visibility == Visibility.Collapsed, "timeline slot editor starts collapsed");
                Click(window, "ToggleCaptionDrawerButton");
                Check(drawerBody.Visibility == Visibility.Visible && captionPanel.Visibility == Visibility.Visible &&
                    chapterPanel.Visibility == Visibility.Collapsed, "caption drawer opens");
                fixtureHost.LastEdits = null;
                Element<TextBox>(window, "SlotCaptionBox").Text = "はじめての海！";
                Click(window, "SaveCaptionButton");
                await UntilAsync(() => fixtureHost.LastEdits is not null);
                JsonArray capEdits = fixtureHost.LastEdits!["edits"]!.AsArray();
                Check(capEdits.Count == 1 &&
                    capEdits[0]!["Media"]!["change"]!["Caption"]!.GetValue<string>() == "はじめての海！",
                    "caption edit sends typed Caption change");
                Click(window, "ToggleChapterDrawerButton");
                Check(drawerBody.Visibility == Visibility.Visible && chapterPanel.Visibility == Visibility.Visible &&
                    captionPanel.Visibility == Visibility.Collapsed, "chapter drawer switches in");
                Click(window, "ToggleChapterDrawerButton");
                Check(drawerBody.Visibility == Visibility.Collapsed, "re-clicking active drawer tab collapses body");

                Element<TabControl>(window, "TimelineTabs").SelectedIndex = 1;
                await UntilAsync(() => Element<Button>(window, "SaveVideoEditButton").IsEnabled);
                Element<ComboBox>(window, "TransitionCombo").SelectedIndex = 1;
                Element<TextBox>(window, "EditorPhotoDurationBox").Text = "2.0";
                Element<CheckBox>(window, "ShowCaptureDateCheck").IsChecked = true;
                Element<CheckBox>(window, "OpeningSlideCheck").IsChecked = true;
                Element<TextBox>(window, "OpeningTitleBox").Text = "2026年 夏の思い出";
                Element<TextBox>(window, "OpeningSubtitleBox").Text = "家族旅行";
                Element<CheckBox>(window, "EndingSlideCheck").IsChecked = true;
                Element<TextBox>(window, "EndingTitleBox").Text = "Thank you!";
                Click(window, "SaveVideoEditButton");
                await UntilAsync(() => fixtureHost.LastSettings is not null);
                JsonObject savedSettings = fixtureHost.LastSettings!["settings"]!.AsObject();
                Check(savedSettings["photo_duration_ms"]!.GetValue<uint>() == 2000 &&
                    savedSettings["transition"]!.GetValue<string>() == "Crossfade" &&
                    savedSettings["show_capture_date"]!.GetValue<bool>() &&
                    savedSettings["opening_slide"]!["title"]!.GetValue<string>() == "2026年 夏の思い出" &&
                    savedSettings["ending_slide"]!["title"]!.GetValue<string>() == "Thank you!" &&
                    fixtureHost.LastSettings!["reselect"]?.GetValue<bool>() == true,
                    "video editor saves slides, transition, duration, and capture date");

                // Verify ExportButton remains reachable without scrolling at minimum window size (900x620).
                window.Width = window.MinWidth;
                window.Height = window.MinHeight;
                window.UpdateLayout();
                await Dispatcher.Yield(DispatcherPriority.Render);
                Element<TabControl>(window, "TimelineTabs").SelectedIndex = 0;
                window.UpdateLayout();
                await Dispatcher.Yield(DispatcherPriority.Render);
                var exportBtn = Element<Button>(window, "ExportButton");
                var rootEl = (FrameworkElement)window.Content;
                Rect exportBounds = exportBtn.TransformToAncestor(rootEl).TransformBounds(new Rect(exportBtn.RenderSize));
                Check(!exportBounds.IsEmpty && new Rect(rootEl.RenderSize).Contains(exportBounds),
                    "ExportButton fits within minimum 900x620 viewport");

                // Exercise batch photo export, default template save/reset, and one-click aspect duplication.
                Check(Element<Button>(window, "ExportPhotosButton").IsEnabled &&
                    Element<Button>(window, "ExportCoverButton").IsEnabled,
                    "batch photo copy and cover export buttons are enabled with a clean plan");
                Click(window, "ExportPhotosButton");
                await UntilAsync(() => fixtureHost.LastPhotosExport is not null);
                Check(fixtureHost.LastPhotosExport!["output_directory"]!.GetValue<string>() == @"C:\LoomentDemo\SelectedPhotos",
                    "batch photo copy sends selected folder to export_photos");

                Element<TabControl>(window, "TimelineTabs").SelectedIndex = 1;
                Click(window, "SaveDefaultTemplateButton");
                await UntilAsync(() => windowPrefs.GetDefaultTemplate() is not null);
                Check(Element<Button>(window, "ResetDefaultTemplateButton").Visibility == Visibility.Visible,
                    "saving default template reveals reset button");
                Click(window, "ResetDefaultTemplateButton");
                Check(windowPrefs.GetDefaultTemplate() is null &&
                    Element<Button>(window, "ResetDefaultTemplateButton").Visibility == Visibility.Collapsed,
                    "resetting default template clears preference");

                Check((string)Element<Button>(window, "DuplicateAspect1Button").Content == "縦長 9:16 で複製",
                    "landscape project offers one-click 9:16 duplication");
                Click(window, "DuplicateAspect1Button");
                await UntilAsync(() => fixtureHost.LastDuplicate is not null);
                Check(fixtureHost.LastDuplicate!["include_plan"]?.GetValue<bool>() == true &&
                    fixtureHost.LastDuplicate!["output"]?.GetValue<string>() == "Portrait1080p",
                    "one-click aspect duplication sends include_plan and target output");
                if (Directory.Exists(tempPrefDir))
                {
                    Directory.Delete(tempPrefDir, recursive: true);
                }

                var samples = new List<double>();
                for (int count = 0; count < 36; count++)
                {
                    long started = Stopwatch.GetTimestamp();
                    navigation.SelectedIndex = count % 6;
                    window.UpdateLayout();
                    await Dispatcher.Yield(DispatcherPriority.Render);
                    samples.Add(Stopwatch.GetElapsedTime(started).TotalMilliseconds);
                }
                Console.WriteLine($"native_views=6 sample_count={samples.Count} fixture_navigation_p95_ms={P95(samples):F2}");
                status = 0;
            }
            catch (Exception error)
            {
                Console.Error.WriteLine(error);
                Console.Error.WriteLine(Element<TextBlock>(window, "StatusText").Text);
            }
            finally
            {
                window.Close();
                await window.CloseHostAsync();
                app.Shutdown(status);
            }
        };
        return app.Run();
    }

    private static int RunConnectedWindow(bool checkSplit = false)
    {
        var app = new Application { ShutdownMode = ShutdownMode.OnExplicitShutdown };
        var window = new MainWindow(syntheticTest: true);
        int status = 1;
        app.Startup += async (_, _) =>
        {
            try
            {
                window.Show();
                await OpenSyntheticReviewAsync(window);
                if (checkSplit)
                {
                    await CheckConnectedBurstSplitAsync(window);
                }
                else
                {
                    string output = await CheckConnectedEditsAsync(window);
                    Console.WriteLine($"synthetic_review_capture={output}");
                }
                status = 0;
            }
            catch (Exception error)
            {
                Console.Error.WriteLine(error.Message);
                Console.Error.WriteLine(Element<TextBlock>(window, "StatusText").Text);
            }
            finally
            {
                window.Close();
                await window.CloseHostAsync();
                app.Shutdown(status);
            }
        };
        return app.Run();
    }

    private static async Task OpenSyntheticReviewAsync(MainWindow window)
    {
        await UntilAsync(() => Element<Button>(window, "DemoButton").IsEnabled);
        Click(window, "DemoButton");
        await UntilAsync(() => Element<Button>(window, "ScanButton").IsEnabled);
        Click(window, "ScanButton");
        await UntilAsync(() => Element<TextBlock>(window, "JobTitle").Text.Contains("完了", StringComparison.Ordinal));
        var navigation = Element<ListBox>(window, "Navigation");
        navigation.SelectedIndex = 2;
        await UntilAsync(() => Element<Button>(window, "SaveAndPlanButton").IsEnabled);
        Click(window, "SaveAndPlanButton");
        await UntilAsync(() => navigation.SelectedIndex == 3 &&
            Element<ListBox>(window, "CatalogList").Items.Count > 0);
    }

    private static async Task<string> CheckConnectedEditsAsync(MainWindow window)
    {
        var catalog = Element<ListBox>(window, "CatalogList");
        var picker = Element<ComboBox>(window, "BurstSlotPicker");
        var ready = Element<Button>(window, "SelectAgainButton");
        await UntilAsync(() => ready.IsEnabled && Element<Image>(window, "ReviewPreview").Source is not null);
        SelectionSlot pin = picker.Items.Cast<SelectionSlot>().First(slot => slot.Manual is null);
        catalog.SelectedItem = catalog.Items.Cast<PhotoCard>().First(photo => photo.Asset == pin.Selected);
        Check(Element<Button>(window, "PinButton").IsEnabled, "connected pin enabled");
        Click(window, "PinButton");
        await UntilAsync(() => ready.IsEnabled && picker.Items.Cast<SelectionSlot>().Any(slot =>
            slot.Selected == pin.Selected && slot.Manual?.Decision == "Pin"));
        Click(window, "UndoButton");
        await UntilAsync(() => ready.IsEnabled && picker.Items.Cast<SelectionSlot>().Any(slot =>
            slot.Selected == pin.Selected && slot.Manual is null));

        Element<TabControl>(window, "ReviewTabs").SelectedIndex = 1;
        var burst = Element<ListBox>(window, "BurstList");
        var swap = Element<Button>(window, "SwapButton");
        await UntilAsync(() => ready.IsEnabled);
        foreach (SelectionSlot slot in picker.Items.Cast<SelectionSlot>().Where(slot => slot.BurstAnchor is not null).ToArray())
        {
            picker.SelectedItem = slot;
            await UntilAsync(() => ready.IsEnabled);
            if (!swap.IsEnabled || burst.SelectedItem is not PhotoCard { Asset: { } replacement })
            {
                continue;
            }
            await UntilAsync(() => burst.Items.Count >= 2 && burst.Items.Cast<PhotoCard>().All(photo => photo.Thumbnail is not null) &&
                Element<Image>(window, "ReviewPreview").Source is not null);
            string output = CaptureReview(window);
            Click(window, "SwapButton");
            await UntilAsync(() => ready.IsEnabled && picker.Items.Cast<SelectionSlot>().Any(item =>
                item.Selected == replacement && item.Slot == slot.Slot) &&
                picker.Items.Cast<SelectionSlot>().All(item => item.Selected != slot.Selected));
            Click(window, "UndoButton");
            await UntilAsync(() => ready.IsEnabled && picker.Items.Cast<SelectionSlot>().Any(item =>
                item.Selected == slot.Selected && item.Slot == slot.Slot));
            Console.WriteLine("connected_window_pin_undo=true connected_window_burst_swap_undo=true");
            return output;
        }
        throw new InvalidOperationException("connected window did not display a replaceable burst");
    }

    private static async Task CheckConnectedBurstSplitAsync(MainWindow window)
    {
        var picker = Element<ComboBox>(window, "BurstSlotPicker");
        var list = Element<ListBox>(window, "BurstList");
        var ready = Element<Button>(window, "SelectAgainButton");
        var split = Element<Button>(window, "SplitBurstButton");
        await UntilAsync(() => ready.IsEnabled);
        Element<TabControl>(window, "ReviewTabs").SelectedIndex = 1;
        await UntilAsync(() => ready.IsEnabled);
        foreach (SelectionSlot slot in picker.Items.Cast<SelectionSlot>().Where(item => item.BurstAnchor is not null).ToArray())
        {
            picker.SelectedItem = slot;
            await UntilAsync(() => ready.IsEnabled);
            if (!split.IsEnabled || list.SelectedItem is not PhotoCard { Selected: false, Asset: { } member })
            {
                continue;
            }
            Click(window, "SplitBurstButton");
            await UntilAsync(() => ready.IsEnabled && picker.Items.Cast<SelectionSlot>().Any(item => item.Selected == slot.Selected));
            picker.SelectedItem = picker.Items.Cast<SelectionSlot>().First(item => item.Selected == slot.Selected);
            await UntilAsync(() => ready.IsEnabled && list.Items.Count > 0 && list.Items.Cast<PhotoCard>().All(item => item.Asset != member));
            Check(!split.IsEnabled, "original two-frame burst is now a singleton");
            Click(window, "UndoButton");
            await UntilAsync(() => ready.IsEnabled && picker.Items.Cast<SelectionSlot>().Any(item => item.Selected == slot.Selected));
            picker.SelectedItem = picker.Items.Cast<SelectionSlot>().First(item => item.Selected == slot.Selected);
            await UntilAsync(() => ready.IsEnabled && split.IsEnabled && list.Items.Cast<PhotoCard>().Any(item => item.Asset == member));
            Console.WriteLine("connected_burst_split=true connected_burst_undo=true");
            return;
        }
        throw new InvalidOperationException("connected window did not display a separable burst");
    }

    private static string CaptureReview(MainWindow window)
    {
        window.UpdateLayout();
        var content = (FrameworkElement)window.Content;
        var dpi = VisualTreeHelper.GetDpi(content);
        int width = (int)Math.Ceiling(content.ActualWidth * dpi.DpiScaleX);
        int height = (int)Math.Ceiling(content.ActualHeight * dpi.DpiScaleY);
        var bitmap = new RenderTargetBitmap(width, height, dpi.PixelsPerInchX, dpi.PixelsPerInchY, PixelFormats.Pbgra32);
        bitmap.Render(content);
        byte[] corner = new byte[4];
        bitmap.CopyPixels(new Int32Rect(width - 1, 0, 1, 1), corner, 4, 0);
        Check(corner[3] == 255, "opaque review canvas");
        string local = Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData);
        Check(HostProcess.IsLocalAppDirectory(local), "local capture root");
        string directory = Path.Combine(local, "LoomentDesktopSmoke");
        Directory.CreateDirectory(directory);
        Check(HostProcess.IsLocalAppDirectory(directory), "local capture directory");
        string path = Path.Combine(directory, $"review-{Guid.NewGuid():N}.png");
        using FileStream file = File.Open(path, FileMode.CreateNew, FileAccess.Write);
        var encoder = new PngBitmapEncoder();
        encoder.Frames.Add(BitmapFrame.Create(bitmap));
        encoder.Save(file);
        return path;
    }

    private static async Task CheckRealHostAsync(string? encoderDirectory)
    {
        long projectId = 0;
        long? revision = null;
        try
        {
            await using (IHostSession host = HostProcess.Launch())
            {
                Hello hello = await host.CallAsync<Hello>("hello", new { });
                Check(hello.Mode == "synthetic_only", "host scope");
                ProjectView demo = await host.CallAsync<ProjectView>("demo_create", new { });
                projectId = demo.Project.Project;
                SourcePage sources = await host.CallAsync<SourcePage>("sources_page", new { after = (string?)null, limit = 40 });
                SourceRow source = sources.Items.First(row => row.Kind == "NativeLocal");
                JobInfo job = await host.CallAsync<JobInfo>("scan_start", new { source_id = source.SourceId });
                JobInfo settled = await WaitForJobAsync(host, job);
                Check(settled.State == "succeeded", "real scan failed: " + settled.State);
                ProjectView planView = await host.CallAsync<ProjectView>("reselect", new
                {
                    project_id = projectId, expected_revision = demo.Project.Revision
                });
                PlanInfo plan = planView.Plan ?? throw new InvalidOperationException("no persisted real plan");
                Check(plan.SlotCount > 0, "real plan has no candidates");
                Page<SelectionSlot> slots = await host.CallAsync<Page<SelectionSlot>>("plan_page", new
                {
                    project_id = projectId, selection_revision = plan.Revision, after = (long?)null, limit = 40
                });
                foreach (SelectionSlot slot in slots.Items)
                {
                    if (slot.BurstAnchor is not AssetKey anchor)
                    {
                        continue;
                    }
                    Page<BurstMember> memberPage = await host.CallAsync<Page<BurstMember>>("burst_members_page", new
                    {
                        project_id = projectId, selection_revision = plan.Revision, anchor, after = (long?)null, limit = 40
                    });
                    BurstMember? alternate = memberPage.Items.FirstOrDefault(member => !member.Selected);
                    if (alternate is null)
                    {
                        continue;
                    }
                    ThumbnailReply thumb = await host.CallAsync<ThumbnailReply>("thumbnail", new { asset = alternate.Source });
                    Check(thumb.Decode(alternate.Source).PixelWidth > 0, "real approved thumbnail");
                    ProjectView changed = await host.CallAsync<ProjectView>("apply_edits", new
                    {
                        project_id = projectId, expected_revision = plan.Revision, edits = Edits.Replace(slot, alternate.Asset)
                    });
                    revision = changed.Project.Revision;
                    ProjectView revised = await host.CallAsync<ProjectView>("reselect", new
                    {
                        project_id = projectId, expected_revision = changed.Project.Revision
                    });
                    revision = revised.Project.Revision;
                    Page<SelectionSlot> updated = await host.CallAsync<Page<SelectionSlot>>("plan_page", new
                    {
                        project_id = projectId, selection_revision = revision, after = (long?)null, limit = 40
                    });
                    Check(updated.Items.Any(item => item.Selected == alternate.Asset && item.Slot == slot.Slot)
                        && updated.Items.All(item => item.Selected != slot.Selected), "real swap did not persist");
                    Console.WriteLine($"host_scan_state={settled.State} host_plan_slots={plan.SlotCount} real_burst_members={memberPage.Items.Count}");
                    if (encoderDirectory is not null)
                    {
                        await CheckRealExportAsync(host, encoderDirectory, projectId, revised.Project.Revision);
                    }
                    break;
                }
            }

            Check(revision is not null, "real synthetic demo did not contain a replaceable burst");
            await using (IHostSession host = HostProcess.Launch())
            {
                var durations = new List<double>();
                for (int count = 0; count < 30; count++)
                {
                    long started = Stopwatch.GetTimestamp();
                    ProjectView persisted = await host.CallAsync<ProjectView>("project_get", new { project_id = projectId });
                    Check(persisted.Project.Revision == revision && persisted.Plan is not null, "project changed on restart");
                    durations.Add(Stopwatch.GetElapsedTime(started).TotalMilliseconds);
                }
                Console.WriteLine($"host_reads={durations.Count} host_project_read_p95_ms={P95(durations):F2}");
            }
        }
        finally
        {
            if (revision is long expected)
            {
                await using IHostSession host = HostProcess.Launch();
                ProjectView undone = await host.CallAsync<ProjectView>("undo", new
                {
                    project_id = projectId, expected_revision = expected
                });
                await host.CallAsync<ProjectView>("reselect", new
                {
                    project_id = projectId, expected_revision = undone.Project.Revision
                });
                Console.WriteLine("synthetic_swap_restored=true");
            }
        }
    }

    private static async Task CheckRealExportAsync(IHostSession host, string encoderDirectory, long projectId, long revision)
    {
        EncoderInfo encoder = await host.CallAsync<EncoderInfo>("encoder_configure", new { directory = encoderDirectory });
        Check(encoder.State == "verified", "encoder not verified");
        string local = Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData);
        Check(HostProcess.IsLocalAppDirectory(local), "local export test root");
        string directory = Path.Combine(local, $"LoomentDesktopSmokeExport-{Guid.NewGuid():N}");
        Directory.CreateDirectory(directory);
        Check(HostProcess.IsLocalAppDirectory(directory), "local export test directory");
        string output = Path.Combine(directory, "synthetic.mp4");
        JobInfo queued = await host.CallAsync<JobInfo>("export_start", new
        {
            project_id = projectId, expected_revision = revision, output_path = output
        });
        JobInfo stopping = await host.CallAsync<JobInfo>("job_cancel", new { queued.Kind, queued.JobId });
        JobInfo cancelled = await WaitForJobAsync(host, stopping);
        Check(cancelled.State == "cancelled" && !File.Exists(output), "cancelled export published an MP4 or failed to cancel");
        JobInfo retry = await host.CallAsync<JobInfo>("job_retry", new { cancelled.Kind, cancelled.JobId });
        JobInfo completed = await WaitForJobAsync(host, retry);
        Check(completed.State == "succeeded" && completed.JobId != cancelled.JobId, "real export retry failed: " + completed.State);
        using FileStream file = File.OpenRead(output);
        byte[] header = new byte[8];
        file.ReadExactly(header);
        Check(header.AsSpan(4).SequenceEqual("ftyp"u8), "missing MP4 file type");
        Console.WriteLine($"host_export_initial={cancelled.State} host_export_retry={completed.State} synthetic_mp4_bytes={file.Length}");
    }

    private static async Task<JobInfo> WaitForJobAsync(IHostSession host, JobInfo job)
    {
        using var deadline = new CancellationTokenSource(TimeSpan.FromSeconds(30));
        while (job.Running)
        {
            await Task.Delay(100, deadline.Token);
            job = await host.CallAsync<JobInfo>("job_get", new { job.Kind, job.JobId }, deadline.Token);
        }
        return job;
    }

    private static double P95(List<double> values)
    {
        values.Sort();
        return values[(int)Math.Ceiling(values.Count * 0.95) - 1];
    }

    private static T Element<T>(Window window, string name) where T : FrameworkElement =>
        (T)(window.FindName(name) ?? throw new InvalidOperationException(name));

    private static void Click(Window window, string element) =>
        Element<Button>(window, element).RaiseEvent(new RoutedEventArgs(Button.ClickEvent));

    private static async Task UntilAsync(Func<bool> condition)
    {
        for (int tries = 0; tries < 1000; tries++)
        {
            if (condition())
            {
                return;
            }
            await Task.Delay(20);
        }
        throw new InvalidOperationException("window did not reach the expected test state");
    }

    private static void ExpectFault(Action call, string code)
    {
        try
        {
            call();
        }
        catch (HostFault error) when (error.Code == code)
        {
            return;
        }
        throw new InvalidOperationException($"expected error {code}");
    }

    private static void Check(bool condition, string label)
    {
        if (!condition)
        {
            throw new InvalidOperationException(label);
        }
    }

    private sealed class Fixtures
    {
        internal List<JsonObject> Cases { get; }
        internal Fixtures()
        {
            using Stream stream = typeof(Fixtures).Assembly.GetManifestResourceStream("Looment.Desktop.Tests.Protocol.fixtures.json")
                ?? throw new InvalidOperationException("missing fixture resource");
            Cases = JsonNode.Parse(stream)!.AsArray().Select(node => node!.AsObject()).ToList();
        }
        internal JsonObject Data(string operation) =>
            Cases.First(node => node["name"]!.GetValue<string>() == operation)["response"]!["data"]!.DeepClone().AsObject();
    }

    private sealed class FixtureHost(Fixtures fixtures, int candidateCount = 0, bool editableUnselected = false, bool pagedEntries = false) : IHostSession
    {
        private Dictionary<long, string> _decisions = new() { [5] = "Exclude" };
        private readonly Stack<Dictionary<long, string>> _undo = new();
        private readonly Stack<Dictionary<long, string>> _redo = new();
        internal JsonObject? LastEdits { get; set; }
        internal JsonObject? LastSettings { get; set; }
        internal JsonObject? LastPhotosExport { get; set; }
        internal JsonObject? LastDuplicate { get; set; }
        internal int PeoplePages { get; private set; }
        public Task<T> CallAsync<T>(string operation, object arguments, CancellationToken cancellation = default)
        {
            cancellation.ThrowIfCancellationRequested();
            if (operation == "project_candidates_page" && candidateCount != 0)
            {
                return Task.FromResult((T)(object)MakeCandidatePage(candidateCount, arguments));
            }
            JsonObject data = fixtures.Data(operation == "project_candidates_page" ? "catalog_page" : operation);
            if (operation == "people_prepare")
            {
                JsonNode request = JsonSerializer.SerializeToNode(arguments, Protocol.Json)!;
                if (PeoplePages == 0)
                {
                    Check(request["after"] is null, "the first face preparation page starts without a cursor");
                    data["next_after"] = 32L;
                }
                else if (PeoplePages == 1)
                    Check(request["after"]?.GetValue<long>() == 32L, "face preparation follows the returned cursor");
                PeoplePages++;
            }
            if (pagedEntries && operation == "sources_page")
            {
                JsonNode second = data["items"]![0]!.DeepClone();
                second["source_id"] = "00000000-0000-4000-8000-000000000002";
                data["items"]!.AsArray().Add(second);
            }
            if (pagedEntries && operation == "source_entries_page")
            {
                JsonNode request = JsonSerializer.SerializeToNode(arguments, Protocol.Json)!;
                data["items"]![0]!["source_id"] = request["source_id"]!.DeepClone();
                if (request["after"] is null)
                    data["next_after"] = 20;
                else
                    data["items"]![0]!["location_id"] = 21;
            }
            if (operation == "thumbnail")
            {
                data["asset"] = JsonSerializer.SerializeToNode(arguments, Protocol.Json)!["asset"]!.DeepClone();
            }
            if (operation == "export_photos")
            {
                LastPhotosExport = JsonSerializer.SerializeToNode(arguments, Protocol.Json)!.AsObject();
            }
            if (operation == "project_duplicate")
            {
                LastDuplicate = JsonSerializer.SerializeToNode(arguments, Protocol.Json)!.AsObject();
                if (LastDuplicate["include_plan"]?.GetValue<bool>() == true)
                {
                    data = fixtures.Data("project_duplicate_with_plan");
                }
            }
            if (operation is "catalog_page" or "project_candidates_page")
            {
                JsonNode request = JsonSerializer.SerializeToNode(arguments, Protocol.Json)!;
                Check(request["limit"]!.GetValue<int>() == 40, "catalog page size");
                if (operation == "project_candidates_page")
                {
                    string filter = request["filter"]!.GetValue<string>();
                    Check(filter is "all" or "selected" or "not_selected", "candidate filter value");
                    data["items"]![0]!["selected"] = true;
                    data["items"]![0]!["slot"] = 0;
                    data["items"]![1]!["selected"] = false;
                    data["items"]![1]!["slot"] = null;
                    if (editableUnselected)
                    {
                        data["items"]![1]!["revision_id"] = 11;
                        data["items"]![1]!["available"] = false;
                        data["items"]![1]!["pending_analysis"] = false;
                        data["items"]![1]!["thumbnail_ready"] = true;
                        data["items"]![1]!["format"] = "jpeg";
                    }
                }
                if (request["after"] is JsonNode after)
                {
                    Check(after.GetValue<long>() == 5, "catalog next requested cursor");
                    data["items"]!.AsArray().RemoveAt(1);
                    data["items"]![0]!["media_id"] = 6L;
                    if (operation == "project_candidates_page")
                    {
                        data["items"]![0]!["selected"] = false;
                        data["items"]![0]!["slot"] = null;
                    }
                }
                else
                {
                    data["next_after"] = 5;
                }
                if (operation == "project_candidates_page")
                {
                    var items = data["items"]!.AsArray();
                    string filter = request["filter"]!.GetValue<string>();
                    foreach (JsonNode item in items.OfType<JsonNode>().ToArray())
                    {
                        if (editableUnselected)
                        {
                            long id = item["media_id"]!.GetValue<long>();
                            _decisions.TryGetValue(id, out string? decision);
                            bool chosen = decision == "Pin" || decision is null && id == 4;
                            item["manual_decision"] = decision;
                            item["has_manual_edit"] = decision is not null;
                            item["selected"] = chosen;
                            item["slot"] = chosen ? (id == 4 ? 0 : 1) : null;
                        }
                        bool selected = item["selected"]!.GetValue<bool>();
                        if (filter == "selected" && !selected || filter == "not_selected" && selected)
                            items.Remove(item);
                    }
                    if (filter != "all")
                        data["next_after"] = null;
                }
            }
            if (operation == "project_settings")
            {
                JsonObject request = JsonSerializer.SerializeToNode(arguments, Protocol.Json)!.AsObject();
                LastSettings = request;
                if (request["reselect"]?.GetValue<bool>() == true)
                {
                    data = fixtures.Data("project_settings_video_options");
                }
                data["project"]!["settings"] = request["settings"]!.DeepClone();
            }
            if (operation is "apply_edits" or "undo" or "redo")
            {
                JsonObject request = JsonSerializer.SerializeToNode(arguments, Protocol.Json)!.AsObject();
                if (operation == "apply_edits")
                {
                    LastEdits = request;
                }
                if (request["reselect"]?.GetValue<bool>() == true)
                {
                    // The edit and its new selection arrive in one reply.
                    data = fixtures.Data("reselect");
                    data["project"]!["revision"] = 5;
                    data["plan"]!["revision"] = 5;
                }
                if (editableUnselected)
                {
                    if (operation == "apply_edits")
                    {
                        _undo.Push(new Dictionary<long, string>(_decisions));
                        _redo.Clear();
                        JsonNode media = request["edits"]![0]!["Media"]!;
                        long id = media["base"]!["media_id"]!.GetValue<long>();
                        if (media["change"] is JsonObject change)
                            _decisions[id] = change["Decision"]!.GetValue<string>();
                        else
                            _decisions.Remove(id);
                    }
                    else if (operation == "undo")
                    {
                        _redo.Push(_decisions);
                        _decisions = _undo.Pop();
                    }
                    else
                    {
                        _undo.Push(_decisions);
                        _decisions = _redo.Pop();
                    }
                    data["project"]!["can_undo"] = _undo.Count > 0;
                    data["project"]!["can_redo"] = _redo.Count > 0;
                }
            }
            if (operation == "reselect" && LastEdits is not null)
            {
                data["project"]!["revision"] = 5;
                data["plan"]!["revision"] = 5;
            }
            return Task.FromResult(data.Deserialize<T>(Protocol.Json)
                ?? throw new InvalidOperationException(operation));
        }

        public ValueTask DisposeAsync() => ValueTask.CompletedTask;
    }
}
