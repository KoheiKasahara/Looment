namespace Momentia.Desktop;

internal static class Labels
{
    internal static string Reason(string reason) => reason switch
    {
        "Pinned" => "手動固定",
        "Included" => "手動採用",
        "ManualOrder" => "手動順序",
        "TimeBin" => "期間全体から配分",
        "RoundRobin" => "日・イベントの枠から採用",
        _ => "採用理由不明"
    };

    internal static string Notice(string kind) => kind switch
    {
        "MissingTarget" => "対象の版が見つかりません",
        "StaleRevision" or "ContentChanged" => "固定した版の内容が変わりました",
        "Unavailable" => "素材の再接続が必要です",
        "NeedsAnalysis" or "IncompatibleFeatures" => "索引を更新して再解析してください",
        "OutsidePeriod" => "撮影日が対象期間外です",
        "ContentExcluded" => "除外した内容が手動採用されています",
        "DuplicateContent" => "同一内容が複数固定されています",
        "BurstCap" => "同じ連写から複数枚が固定されています",
        "EventCap" => "イベントの上限を超えています",
        "DayCap" => "1日の上限を超えています",
        "MonthCap" => "1か月の上限を超えています",
        "TotalCap" => "目標枚数を超えています",
        "OrderConflict" => "手動順序が重複しています",
        "OrderOutOfRange" => "指定した順序は採用枠の範囲外です",
        "UnresolvedDate" => "撮影日時不明。必要なら日時を補正してください",
        "LowTexture" => "特徴が少ないため別の候補として保持",
        "CandidateLimit" => "比較上限に達したため別の候補として保持",
        "Ambiguous" => "類似判定が曖昧なため別の候補として保持",
        "ExactCopy" => "同一内容の確認済みコピーを使用",
        _ => "手動編集の確認が必要です"
    };

    internal static string Source(string kind) => kind switch
    {
        "DriveMirror" => "Drive ミラー",
        "DriveStream" => "Drive ストリーミング",
        "UnverifiedProvider" => "種類未確認の保存元",
        _ => "ローカル保存元"
    };

    internal static string Guidance(string value) => value switch
    {
        "ReconnectLocalSource" => "外付けドライブなどの保存元を再接続してください。",
        "PrepareLocalMirrorCopy" => "ミラー済みで実体のあるローカルコピーを用意してください。",
        "SaveSelectedFileOfflineThenCopyLocally" => "オンライン専用ファイルを読むとDriveがダウンロードします。Driveで対象をオフラインにしてからローカルコピーを用意してください。",
        "VerifyProviderBeforeReading" => "提供元の種類とオフライン利用可否を確認してください。",
        _ => "保存元は読み取り専用です。再走査で索引を更新できます。"
    };

    internal static string Format(string value) => value switch
    {
        "jpeg" => "JPEG", "png" => "PNG", "heic" => "HEIC / HEIF", "video" => "動画", "other" => "その他", _ => "形式不明"
    };

    internal static string Entry(string value) => value switch
    {
        "ready" => "利用可能", "pending" => "解析待ち", "unsupported" => "未対応", "skipped" => "スキップ",
        "missing" => "見つかりません", "unavailable" => "未接続・未取得", _ => "状態不明"
    };

    internal static string TimeSource(string value) => value switch
    {
        "original_exif" => "撮影日時",
        "digitized_exif" => "デジタル化日時",
        "modified_exif" => "EXIF 更新日時",
        "file_mtime" => "ファイル更新日時",
        _ => "撮影日時不明"
    };

    internal static string Job(string state) => state switch
    {
        "queued" => "待機中", "running" => "処理中", "cancelling" => "キャンセル中",
        "succeeded" => "完了", "blocked" => "確認待ち", "cancelled" => "キャンセル済み",
        "failed" => "失敗", "interrupted" => "中断", _ => "状態不明"
    };

    internal static string Error(string code) => code switch
    {
        "host_missing" => "同じフォルダーにローカルホストがありません。",
        "host_unavailable" or "host_disconnected" => "ローカルホストに接続できません。再接続してください。",
        "host_timeout" => "ホストの応答がありません。処理状態を確認してから再接続してください。",
        "host_restart_required" => "診断ポリシーを確認できなくなりました。Momentiaを終了し、起動し直してください。",
        "host_busy" => "走査または書き出し中です。完了画面で進捗を確認してください。",
        "host_restarted" => "前回の処理は中断されました。再試行で同じ処理を続けられます。",
        "job_cancelled" => "この処理はキャンセルされました。",
        "job_missing" => "この合成プロジェクトのジョブが見つかりません。",
        "privacy_policy" or "unsupported_scope" => "合成素材の診断ポリシーを確認できません。",
        "protocol_error" => "ホストの応答を確認できません。同じ版のホストへ再接続してください。",
        "project_revision_changed" => "プロジェクトが更新されました。現在の版を表示します。編集内容を確認してから操作してください。",
        "selection_asset_changed" or "selection_edit_stale" => "素材の版が変わりました。保存元と要確認項目を確認してください。",
        "selection_plan_needs_review" => "書き出す前に、候補レビューの要確認項目を解決してください。",
        "selection_plan_missing" or "selection_plan_empty" => "書き出せる採用枠がありません。期間を確認して再選別してください。",
        "selection_burst_split_invalid" => "この版の連写からは分離できません。再選別して連写を開き直してください。",
        "output_conflict" or "export_output_exists" => "同名の出力があります。別のファイル名を選んでください。",
        "source_privacy_gate_pending" => "個人フォルダーの登録は無効です。合成デモを利用できます。",
        "source_confirmation_invalid" => "保存元の確認が期限切れです。フォルダーを選び直してください。",
        "waiting_source" or "source_unavailable" or "source_eligibility_unverified" =>
            "保存元・索引を開き、必要なら保存元を再接続して索引を更新してください。",
        "encoder_unavailable" or "encoder_unconfigured" or "encoder_unverified" => "検証済みエンコーダを設定してください。",
        "export_storage_error" => "書き出し先の空き容量と書き込み可否を確認してください。",
        "unsupported_format" => "この形式は現在の対象外です。",
        "thumbnail_invalid" => "サムネイルの形式を確認できません。",
        "request_too_large" => "一度に適用する編集を分けてください。",
        _ => $"操作を完了できませんでした（{code}）。"
    };

    internal static string Count(ulong? count) => count?.ToString("N0") ?? "不明";
}
