namespace Looment.Desktop;

internal static class Labels
{
    internal static string Reason(string reason) => reason switch
    {
        "Pinned" => "★ 必ず入れる（手動）",
        "Included" => "手動で採用",
        "ManualOrder" => "順番を手動設定",
        "TimeBin" => "期間全体からバランスよく選出",
        "RoundRobin" => "日付・場面ごとに選出",
        "Undated" => "撮影日時不明の写真から自動選出",
        _ => "自動選出"
    };

    /// Plain reasons for an automatic choice, joined for one line. Manual
    /// choices explain themselves, so only the grouping facts are shown there.
    internal static string Insight(string reason, SlotDetail? detail)
    {
        if (detail is null)
        {
            return "";
        }
        var parts = new List<string>();
        if (detail.GroupSize > 1)
        {
            parts.Add(detail.SimilarScenes > 1
                ? $"連写・似た写真 {detail.GroupSize} 枚から1枚"
                : $"連写 {detail.GroupSize} 枚から1枚");
        }
        bool automatic = reason is "TimeBin" or "RoundRobin" or "Undated";
        if (automatic && detail.AvoidedShake)
        {
            parts.Add("手振れの少ない写真を優先");
        }
        if (automatic && detail.People)
        {
            parts.Add("人が写った写真を優先");
        }
        if (detail.NewPlace)
        {
            parts.Add("撮影場所が変わった場面");
        }
        if (automatic && detail.SceneChoices > 1)
        {
            parts.Add($"この場面の候補 {detail.SceneChoices} 件から");
        }
        return string.Join(" ・ ", parts);
    }

    internal static string Notice(string kind) => kind switch
    {
        "MissingTarget" => "元の写真が見つかりません（移動または削除された可能性があります）",
        "StaleRevision" or "ContentChanged" => "指定した写真の内容が変更されています",
        "Unavailable" => "写真フォルダーに接続できません（ドライブ等を確認してください）",
        "NeedsAnalysis" or "IncompatibleFeatures" => "写真フォルダーを更新して、もう一度読み込んでください",
        "OutsidePeriod" => "撮影日が設定した期間の外にあります",
        "ContentExcluded" => "「使わない」にした写真と同じものが採用されています",
        "DuplicateContent" => "同じ写真が複数回「必ず入れる」に指定されています",
        "BurstCap" => "同じ連写から複数枚が「必ず入れる」に指定されています",
        "EventCap" => "同じ場面（イベント）の上限枚数を超えています",
        "DayCap" => "1日あたりの上限枚数を超えています",
        "MonthCap" => "1か月あたりの上限枚数を超えています",
        "TotalCap" => "設定した目標枚数を超えています",
        "OrderConflict" => "手動で指定した順番が重複しています",
        "OrderOutOfRange" => "指定した順番が動画の枚数の範囲外です",
        "UnresolvedDate" => "撮影日時が不明です（必要なら「撮影日時を直す」から設定できます）",
        "LowTexture" => "特徴が少ないため別の候補として残しています",
        "CandidateLimit" => "比較件数の上限に達したため別の候補として残しています",
        "Ambiguous" => "似ているかの判定が難しいため別の候補として残しています",
        "ExactCopy" => "同じ内容の確認済みコピーを使用しています",
        _ => "手動の設定を確認してください"
    };

    internal static string Source(string kind) => kind switch
    {
        "DriveMirror" => "Drive 同期フォルダー",
        "DriveStream" => "Drive ストリーミング",
        "UnverifiedProvider" => "未確認のフォルダー",
        _ => "サンプル写真フォルダー"
    };

    internal static string Guidance(string value) => value switch
    {
        "ReconnectLocalSource" => "外付けドライブなどが外れている可能性があります。接続を確認するか「フォルダーを再指定」してください。",
        "PrepareLocalMirrorCopy" => "PC本体に実体のあるローカルコピーを用意して選んでください。",
        "SaveSelectedFileOfflineThenCopyLocally" => "オンライン専用ファイルは対象外です。PCにダウンロードしたローカルコピーを用意してください。",
        "VerifyProviderBeforeReading" => "PC本体に保存されたローカルフォルダーか確認してください。",
        _ => "写真は読み取り専用で安全に扱われます（元の写真が変更・削除されることはありません）。"
    };

    internal static string Format(string value) => value switch
    {
        "jpeg" => "JPEG",
        "png" => "PNG",
        "heic" => "HEIC",
        "video" => "動画",
        "other" => "その他",
        _ => "不明"
    };

    internal static string Entry(string value) => value switch
    {
        "ready" => "準備OK",
        "pending" => "読み込み待ち",
        "unsupported" => "非対応",
        "skipped" => "対象外",
        "missing" => "見つかりません",
        "unavailable" => "未接続",
        _ => "確認中"
    };

    internal static string TimeSource(string value) => value switch
    {
        "original_exif" => "撮影日時",
        "digitized_exif" => "デジタル化日時",
        "modified_exif" => "更新日時（EXIF）",
        "file_mtime" => "ファイル更新日時",
        _ => "日時不明"
    };

    internal static string Job(string state) => state switch
    {
        "queued" => "待機中",
        "running" => "処理中",
        "cancelling" => "中止しています",
        "succeeded" => "完了",
        "blocked" => "確認待ち",
        "cancelled" => "キャンセル済み",
        "failed" => "失敗",
        "interrupted" => "中断",
        _ => "状態不明"
    };

    internal static string Error(string code) => code switch
    {
        "host_missing" => "アプリの実行ファイルが不足しています。アプリを入れ直してください。",
        "host_unavailable" or "host_disconnected" or "host_reconnect" => "アプリの処理を再開できませんでした。「再試行」を押してください。",
        "host_catalog_in_use" => "別の Looment が保存済みのプロジェクトを使用中です。先に開いた Looment を閉じてから、「再試行」を押してください。",
        "host_timeout" => "応答に時間がかかっています。少し待ってから「再試行」を押してください。",
        "host_restart_required" => "安全設定を確認できなくなりました。Loomentを一度閉じて、起動し直してください。",
        "host_busy" => "いま別の処理を実行中です。「処理の進捗・履歴」で完了をお待ちください。",
        "host_restarted" => "前回の処理は中断されました。「再試行する」を押すとやり直せます。",
        "job_cancelled" => "処理を中止しました。",
        "job_missing" => "指定された処理履歴が見つかりませんでした。",
        "privacy_policy" => "Windows のクラッシュダンプの保存先を確認できません。保存先が、このユーザーの LocalAppData 内にある同期対象外のフォルダーか確認してください。",
        "app_location_unsafe" => "アプリの保存場所を確認できません。Looment 一式を PC 本体の通常のフォルダーに展開して起動してください。",
        "local_profile_unsafe" => "Windows のユーザーフォルダーと LocalAppData が、PC 本体の通常のフォルダーか確認してください。",
        "local_scratch_unavailable" => "作業フォルダーを使用できません。%LOCALAPPDATA%\\LoomentDesktopScratch の場所と書き込み権限を確認してください。",
        "unsupported_scope" => "アプリの起動モードが一致しません。正しい方法で起動し直してください。",
        "protocol_error" => "内部通信の応答を確認できませんでした。「再試行」を押してください。",
        "project_revision_changed" => "プロジェクトが更新されたため最新の内容を表示しました。内容を確認してから操作してください。",
        "selection_asset_changed" or "selection_edit_stale" => "写真ファイルが変更されています。「写真を読み込む」と「確認が必要」タブを確認してください。",
        "selection_plan_needs_review" => "動画を作る前に、「写真を選ぶ」の「確認が必要」タブにある項目を解消してください。",
        "selection_plan_missing" or "selection_plan_empty" => "動画に入れられる写真がありません。「期間と枚数」で対象期間を見直してみてください。",
        "selection_burst_split_invalid" => "この連写グループからは分けられませんでした。「自動で選び直す」後にやり直してください。",
        "output_conflict" or "export_output_exists" => "同じ名前のファイルがすでにあります。別のファイル名を選んでください。",
        "source_privacy_gate_pending" => "個人フォルダーの登録は無効です。サンプル写真でお試しいただけます。",
        "source_confirmation_invalid" => "確認の有効期限が切れました。もう一度フォルダーを選び直してください。",
        "waiting_source" or "source_unavailable" or "source_eligibility_unverified" =>
            "このフォルダーは使えないか見つかりません。OneDriveなどの同期フォルダー以外（PC本体のフォルダー）を選んで更新してください。",
        "encoder_unavailable" or "encoder_unconfigured" or "encoder_unverified" =>
            "動画作成ツール（FFmpeg）を確認できません。アプリ一式を確認してください。",
        "export_storage_error" => "保存先の空き容量と書き込み権限を確認してください。",
        "unsupported_format" => "この形式には対応していません（対応：JPEG・PNG・HEIC の写真と、MP4・MOV の動画）。",
        "codec_unavailable" =>
            "この写真（HEIC）を開くには、Microsoft Store の「HEIF 画像拡張機能」と「HEVC ビデオ拡張機能」を Windows に入れてから、もう一度「写真を読み込む」を押してください。",
        "catalog_scope_limit" => "写真と動画の合計が多すぎます（上限 20,000 件）。使わないフォルダーを外すか、フォルダーを分けてください。",
        "preview_unavailable" => "この写真はプレビューできませんでした。フォルダーが接続されているか確認してください。",
        "thumbnail_invalid" => "サムネイル画像を表示できませんでした。",
        "request_too_large" => "一度の変更が多すぎます。少しずつ分けて操作してください。",
        "host_job_failed" => "処理中にエラーが起きました。「再試行」を押して処理を再開してください。",
        "host_job_interrupted" => "処理が途中で止まりました。「再試行する」をお試しください。",
        "job_not_retryable" => "この処理は再試行できません。元の画面からやり直してください。",
        "scan_timed_out" => "写真一覧の読み込みに時間がかかりすぎました。「再試行する」をお試しください。",
        "catalog_worker_failed" or "catalog_worker_timed_out" => "写真の読み込みに失敗しました。もう一度お試しください。",
        "catalog_analysis_incomplete" => "一部の写真を読み込めませんでした。フォルダーを確認してやり直してください。",
        "catalog_busy" or "worker_busy" => "読み込み処理が実行中です。少し待ってから操作してください。",
        "source_analysis_confirmation_required" => "写真の解析をやり直すには、「写真を読み込む」画面からもう一度開始してください。",
        "source_missing" or "project_missing" => "フォルダーまたはプロジェクトが見つかりません。開き直してください。",
        "selection_asset_missing" => "写真が見つかりません。「写真を読み込む」で一覧を更新してください。",
        "project_undo_empty" => "これ以上「元に戻す」操作はありません。",
        "project_redo_empty" => "これ以上「やり直す」操作はありません。",
        "project_settings_invalid" => "期間（開始日・終了日）や枚数の入力を確認してください。",
        "host_database_error" or "catalog_database_error" or "project_database_error" =>
            "保存データの読み書きに失敗しました。PCの空き容量を確認し、Loomentを起動し直してください。",
        "thumbnail_unavailable" => "サムネイルを表示できません。",
        "export_path_unsafe" => "この場所には保存できません。PC本体の通常フォルダー（元の写真フォルダー以外）を選んでください。",
        "export_slot_limit" => "この書き出しは枚数制限に達しました。現在の設定で再度お試しください。",
        "export_duration_limit" => "動画の合計時間が上限（10分）を超えています。枚数や1枚の表示秒数を調整してください。",
        "export_timed_out" => "動画の書き出しに時間がかかりすぎました。「再試行する」をお試しください。",
        "export_busy" => "別の動画書き出しが進行中です。完了してからお試しください。",
        "export_image_failed" => "元の写真を読み込めませんでした。フォルダーと「確認が必要」タブを確認してください。",
        "export_encoder_failed" => "動画の書き出しに失敗しました。動画作成ツール（FFmpeg）の設定を確認してください。",
        "export_validation_failed" => "作成した動画ファイルを確認できませんでした。もう一度お試しください。",
        "export_manifest_invalid" or "export_manifest_conflict" => "書き出し記録が一致しませんでした。別のファイル名で保存してください。",
        "encoder_soundtrack_required" => "BGM 付き書き出しに対応したパッケージが必要です。",
        "export_music_unavailable" => "選んだ音楽ファイルが見つかりません。ドライブを確認するか選び直してください。",
        "export_music_changed" => "選んだ音楽ファイルが変更されています。もう一度選び直してください。",
        "export_music_path_unsafe" => "この音楽ファイルは使えません。PC本体に保存された通常のファイルを選んでください。",
        "export_music_unsupported" => "この音楽ファイルは使えません。128MB以下の MP3・M4A・FLAC・WAV を選んでください。",
        "export_music_track_limit" => "BGM に使える曲は5曲までです。",
        "export_music_missing" => "BGM の設定がありますが、1曲目が選ばれていません。音楽ファイルを選び直してください。",
        "encoder_extended_required" =>
            "「ゆっくりズーム」「BGM のビートに合わせた切り替え」や動画素材を使うには、拡張版の動画作成ツール（FFmpeg）が必要です。拡張機能に対応したパッケージを使うか、これらの設定をオフにしてください。",
        "export_video_failed" => "動画素材を読み込めませんでした。動画ファイルが壊れていないか、対応形式（MP4・MOV）か確認してください。",
        "cover_requires_photo" => "カバー画像には写真を選んでください（動画はそのままカバーにできません）。",
        _ => $"操作を完了できませんでした（エラーコード: {code}）。"
    };

    internal static string Count(ulong? count) => count?.ToString("N0") ?? "不明";

    internal static string Transition(string value) => value switch
    {
        "Crossfade" => "クロスフェード",
        "FadeBlack" => "黒フェード",
        "SlideLeft" => "スライド",
        _ => "なし（パッと切替）"
    };

    internal static string PhotoFit(string value) => value switch
    {
        "BlurredBackground" => "ぼかした背景",
        "Fill" => "画面いっぱい",
        _ => "黒い帯"
    };

    internal static string ExportQuality(string value) => value switch
    {
        "Light" => "軽量（720p）",
        "High" => "高画質（1080p）",
        _ => "標準（1080p）"
    };

    internal static string Output(string value) => value switch
    {
        "Portrait1080p" => "縦長",
        "Square1080p" => "正方形",
        _ => "横長"
    };

    internal static string OutputWithRatio(string value) => value switch
    {
        "Portrait1080p" => "縦長 9:16",
        "Square1080p" => "正方形 1:1",
        _ => "横長 16:9"
    };

    internal static string SlideTheme(string value) => value switch
    {
        "Warm" => "あたたか（クリーム）",
        "Forest" => "フォレスト（深緑）",
        "PhotoBlur" => "写真のぼかし（代表写真）",
        _ => "ダーク（黒）"
    };
}
