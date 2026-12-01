using System.IO;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Media;
using Microsoft.Win32;

namespace Looment.Desktop;

public partial class MainWindow
{
    private LocalSourcesState? _localSources;
    private static bool CanEnroll(string? state) => state is "synthetic_test" or "personal_local";
    internal string? SourceDialogDirectory { private get; init; }

    private async Task<LocalSourcesState> ReadLocalSourceStateAsync(IHostSession host)
    {
        LocalSourcesState state = await host.CallAsync<LocalSourcesState>("local_sources_get", new { });
        if (!LocalSourceStateMatches(_expectedMode, state))
        {
            throw new HostFault("protocol_error");
        }
        return state;
    }

    internal static bool LocalSourceStateMatches(string mode, LocalSourcesState state) =>
        (mode, state.State) switch
        {
            ("synthetic_only", "privacy_gate_pending") => state.SourceId is null,
            ("synthetic_only", "synthetic_test") or ("personal_local", "personal_local") =>
                (state.SourceId is null || IsSourceUuid(state.SourceId)) &&
                state.All.All(IsSourceUuid) && state.All.Count <= Math.Max(1, state.MaxSources) &&
                (state.SourceId is null ? state.All.Count == 0 : state.All.Count > 0 && state.All[0] == state.SourceId),
            _ => false
        };

    private void UpdateLocalSourceControls(bool active)
    {
        bool choosing = active && CanEnroll(_localSources?.State) && _view is not null;
        var selected = SourcesList.SelectedItem as SourceRow;
        AddLocalSourceButton.IsEnabled = choosing && _localSources?.CanAddMore == true;
        AddLocalSourceButton.Content = _localSources?.All.Count > 0 ? "別のフォルダーも追加" : "写真フォルダーを選ぶ";
        ReconnectLocalSourceButton.IsEnabled = choosing && selected is { MetadataOnly: true } &&
            _localSources?.All.Contains(selected.SourceId) == true;
        RemoveLocalSourceButton.Visibility = _personalLocal && _localSources?.All.Count > 0 ? Visibility.Visible : Visibility.Collapsed;
        RemoveLocalSourceButton.IsEnabled = ReconnectLocalSourceButton.IsEnabled && _personalLocal;
        ScanButton.Content = selected is { MetadataOnly: true }
            ? (selected.Observed == 0 ? "写真一覧を読み取る" : "写真一覧を再確認")
            : "写真一覧を更新";
        LocalSourceGuidance.Text = _localSources switch
        {
            null => "接続を確認中...",
            { State: "privacy_gate_pending" } => "個人フォルダーの登録は無効です（サンプルをお試しください）",
            { State: "personal_local" } when _view is null => "「① はじめに」からプロジェクトを開いてください",
            { State: "personal_local" } when _localSources.SourceId is null =>
                $"未登録（最大 {_localSources.MaxSources} 個まで登録可）",
            { State: "personal_local" } =>
                $"登録済み：{_localSources.All.Count} / {_localSources.MaxSources} 個",
            _ when _view is null => "プロジェクトを開いてください",
            _ => "フォルダーを登録・再指定できます"
        };
    }

    private bool HasSavedPhotos(SourceRow? source) =>
        _personalLocal && source is { HasAnalyzedPhotos: true, Pending: 0 };

    private void UpdateSourceSteps()
    {
        var selected = SourcesList.SelectedItem as SourceRow;
        bool stepADone = _localSources?.State is "personal_local" or "synthetic_test"
            ? _localSources.All.Count > 0
            : SourcesList.Items.Count > 0;
        bool stepBDone = stepADone && (selected is { Available: true, Observed: > 0 } || HasSavedPhotos(selected));
        bool stepCDone = stepBDone && selected is { Pending: 0 };

        StyleStepCard(SourceStepA, SourceStepATitle, SourceStepADesc,
            done: stepADone, active: !stepADone,
            doneTitle: "フォルダー登録済み", activeTitle: "フォルダーを選ぶ");
        StyleStepCard(SourceStepB, SourceStepBTitle, SourceStepBDesc,
            done: stepBDone, active: stepADone && !stepBDone,
            doneTitle: $"{selected?.Observed ?? 0:N0}件を確認済み", activeTitle: "一覧を確認");
        StyleStepCard(SourceStepC, SourceStepCTitle, SourceStepCDesc,
            done: stepCDone, active: stepBDone && !stepCDone,
            doneTitle: "読み込み完了！", activeTitle: "写真を読み込む");

        var primaryStyle = (Style)FindResource("Primary");
        var defaultStyle = (Style)FindResource(typeof(Button));
        AddLocalSourceButton.Style = !stepADone && AddLocalSourceButton.IsEnabled ? primaryStyle : defaultStyle;
        ScanButton.Style = stepADone && !stepBDone ? primaryStyle : defaultStyle;
        AnalyzeSourceButton.Style = stepBDone && !stepCDone ? primaryStyle : defaultStyle;
        GoToSettingsFromSourcesButton.Visibility = stepCDone && HasMovieFolders && _view is not null ? Visibility.Visible : Visibility.Collapsed;
        GoToSettingsFromSourcesButton.Style = stepCDone ? primaryStyle : (Style)FindResource("SoftButton");
    }

    private static void StyleStepCard(Border card, TextBlock title, TextBlock desc, bool done, bool active, string doneTitle, string activeTitle)
    {
        string state = done ? "done" : active ? "active" : "idle";
        if (UiHints.GetStepState(card) != state && state != "idle")
        {
            Motion.Refresh(card);
        }
        UiHints.SetStepState(card, state);
        title.Text = done ? doneTitle : activeTitle;
    }

    private async void AddLocalSource(object sender, RoutedEventArgs args) => await ChooseLocalSourceAsync(null);

    private async void ReconnectLocalSource(object sender, RoutedEventArgs args)
    {
        if (SourcesList.SelectedItem is SourceRow { MetadataOnly: true } selected)
        {
            await ChooseLocalSourceAsync(selected.SourceId);
        }
    }

    private bool HasMovieFolders => _view?.Project.Settings.SourceIds is not { } ids ||
        _localSources?.All.Any(ids.Contains) == true;

    private Task<ProjectView> SaveMovieFoldersAsync(ProjectInfo project, List<string> ids) =>
        CallAsync<ProjectView>("project_settings", new
        {
            project_id = project.Project, expected_revision = project.Revision,
            settings = project.Settings with { SourceIds = ids }
        });

    private async void ToggleMovieFolder(object sender, RoutedEventArgs args)
    {
        if (sender is not CheckBox { DataContext: SourceRow row } box || _view is null || _localSources is null)
            return;
        bool include = box.IsChecked == true;
        box.SetCurrentValue(CheckBox.IsCheckedProperty, row.UsedByMovie);
        var project = _view.Project;
        await RunAsync(async () =>
        {
            var ids = _localSources.All.Where(id => id == row.SourceId ? include :
                project.Settings.SourceIds?.Contains(id) ?? true).ToList();
            SetProject(await SaveMovieFoldersAsync(project, ids));
            await LoadSourcesAsync(null, row.SourceId);
            ShowStatus("このムービーで使うフォルダーを保存しました。");
        });
    }

    private async Task ChooseLocalSourceAsync(string? sourceId)
    {
        if (!_ready || _busy || _closing || _view is null ||
            _localSources is not { } state || !CanEnroll(state.State) ||
            (sourceId is null ? !state.CanAddMore : !state.All.Contains(sourceId)))
        {
            return;
        }
        bool reconnecting = sourceId is not null;
        await RunAsync(async () =>
        {
            string? directory = ChooseFolderDialog(reconnecting, synthetic: state.State == "synthetic_test");
            if (directory is null)
            {
                ShowStatus("フォルダーの選択を取り消しました。");
                return;
            }
            LocalSourceProposal proposal = await CallAsync<LocalSourceProposal>("local_source_prepare",
                new { directory, reconnect_source_id = sourceId });
            string expected = reconnecting ? "reconnect" : "register";
            if (proposal.Intent != expected || !IsSourceUuid(proposal.ConfirmationId) ||
                proposal.DisplayName.Length is < 1 or > 260 ||
                proposal.DisplayName.IndexOfAny(['\\', '/', '\r', '\n', '\0']) >= 0)
            {
                throw new HostFault("protocol_error");
            }
            if (!ConfirmLocalSourceDialog(proposal.DisplayName, reconnecting) || _closing)
            {
                ShowStatus("フォルダーの登録を取り消しました。");
                return;
            }

            LocalSourceResult result = await CallAsync<LocalSourceResult>("local_source_confirm",
                new { proposal.ConfirmationId });
            if (!IsSourceUuid(result.SourceId) || sourceId is not null && sourceId != result.SourceId)
            {
                throw new HostFault("protocol_error");
            }
            if (!reconnecting && _personalLocal && _view.Project.Settings.SourceIds is { } ids && !ids.Contains(result.SourceId))
            {
                var selected = state.All.Where(ids.Contains).Append(result.SourceId).ToList();
                SetProject(await SaveMovieFoldersAsync(_view.Project, selected));
            }
            await LoadSourcesAsync(null, preferSource: result.SourceId);
            if (_localSources?.All.Contains(result.SourceId) != true)
            {
                throw new HostFault("protocol_error");
            }
            ShowStatus(reconnecting
                ? "フォルダーを再指定しました！右側の「写真一覧を再確認」を押してください。"
                : "写真フォルダーを登録しました！次は右側の「写真一覧を読み取る」を押しましょう。");
        });
    }

    private async void RemoveLocalSource(object sender, RoutedEventArgs args)
    {
        if (!_personalLocal || SourcesList.SelectedItem is not SourceRow { MetadataOnly: true } selected ||
            _localSources?.All.Contains(selected.SourceId) != true)
        {
            return;
        }
        string name = string.IsNullOrWhiteSpace(selected.DisplayName) ? "このフォルダー" : $"「{selected.DisplayName}」";
        MessageBoxResult answer = RunNativeDialog(() => ThemedDialog.Ask(this, "フォルダーを一覧から外す",
            $"{name}を Looment の一覧から外しますか？",
            ["フォルダーの中の写真や動画は削除されません（元のファイルはそのままです）。",
             "このフォルダーを使っているすべてのムービーで、次の写真選びから対象外になります。",
             "同じフォルダーをもう一度追加すると、読み込み済みの情報を引き継げます。"],
            "question",
            [new("キャンセル", MessageBoxResult.No, "GhostButton"), new("一覧から外す", MessageBoxResult.Yes, "DangerSubtleButton")],
            cancelResult: MessageBoxResult.No, focusResult: MessageBoxResult.No));
        if (answer != MessageBoxResult.Yes)
        {
            return;
        }
        await RunAsync(async () =>
        {
            await CallAsync<LocalSourceRemoved>("local_source_remove", new { source_id = selected.SourceId });
            await LoadSourcesAsync(null);
            ShowStatus($"{name}を一覧から外しました。写真のファイルはそのまま残っています。");
        });
    }

    private string? ChooseFolderDialog(bool reconnecting, bool synthetic)
    {
        var dialog = new OpenFolderDialog
        {
            Title = synthetic
                ? (reconnecting ? "再接続する合成フォルダーを選択" : "登録する合成フォルダーを選択")
                : (reconnecting ? "移動後の写真フォルダーを選択" : "写真が入っているフォルダーを選択"),
            InitialDirectory = SourceDialogDirectory ?? "",
            Multiselect = false
        };
        return RunNativeDialog(() => dialog.ShowDialog(this)) == true ? dialog.FolderName : null;
    }

    private bool ConfirmLocalSourceDialog(string displayName, bool reconnecting)
    {
        var dialog = new Window
        {
            Owner = this,
            Title = reconnecting ? "写真フォルダーの再指定" : "写真フォルダーの登録確認",
            Width = 470,
            SizeToContent = SizeToContent.Height,
            ResizeMode = ResizeMode.NoResize,
            WindowStartupLocation = WindowStartupLocation.CenterOwner,
            ShowInTaskbar = false,
            Background = (Brush)FindResource("Paper"),
            FontFamily = FontFamily,
            FontSize = FontSize,
            Language = Language,
            UseLayoutRounding = true
        };
        WindowTheme.Apply(dialog);
        var heading = new TextBlock
        {
            Text = $"「{displayName}」を{(reconnecting ? "再指定" : "登録")}しますか？",
            FontSize = 16,
            FontWeight = FontWeights.SemiBold,
            Foreground = (Brush)FindResource("Ink"),
            TextWrapping = TextWrapping.Wrap,
            Margin = new Thickness(0, 0, 0, 8)
        };
        var body = new TextBlock
        {
            Style = (Style)FindResource("Body"),
            Text = "このフォルダーの写真は読み取り専用で扱います。元の写真が変更・削除されることはありません。\n登録後、「写真一覧を読み取る」から中身を確認できます。"
                + (_personalLocal ? "\n（画像の読み込みとサムネイル作成の前にもう一度確認画面が出ます）" : "")
        };
        var cancel = new Button
        {
            Content = "取り消す",
            IsCancel = true,
            IsDefault = true,
            Style = (Style)FindResource(typeof(Button))
        };
        var confirm = new Button
        {
            Content = reconnecting ? "このフォルダーに再指定" : "このフォルダーを登録",
            Style = (Style)FindResource("Primary")
        };
        cancel.Click += (_, _) => dialog.DialogResult = false;
        confirm.Click += (_, _) => dialog.DialogResult = true;
        dialog.Loaded += (_, _) => cancel.Focus();
        dialog.Content = new StackPanel
        {
            Margin = new Thickness(24, 20, 24, 20),
            Children =
            {
                heading,
                body,
                new WrapPanel
                {
                    Margin = new Thickness(0, 18, 0, 0),
                    HorizontalAlignment = HorizontalAlignment.Right,
                    Children = { cancel, confirm }
                }
            }
        };
        return RunNativeDialog(dialog.ShowDialog) == true;
    }

    internal static string? PersonalFolderPath(string input)
    {
        string path = input.Length >= 2 && input[0] == '"' && input[^1] == '"' ? input[1..^1] : input;
        if (path.Length < 4 || !char.IsAsciiLetter(path[0]) || path[1] != ':' || path[2] != '\\')
        {
            return null;
        }
        char[] invalid = Path.GetInvalidFileNameChars();
        return path[3..].TrimEnd('\\').Split('\\').All(part =>
            part.Length is >= 1 and <= 255 && part[^1] is not (' ' or '.') && part.IndexOfAny(invalid) < 0)
            ? path : null;
    }

    private static bool IsSourceUuid(string value) => Guid.TryParseExact(value, "D", out _);
}
