using System.IO;
using System.Windows;
using System.Windows.Automation;
using System.Windows.Controls;
using Microsoft.Win32;

namespace Momentia.Desktop;

public partial class MainWindow
{
    private LocalSourcesState? _localSources;
    private static bool CanEnroll(string? state) => state is "synthetic_test" or "personal_local";
    internal string? SourceDialogDirectory { private get; init; }

    private async Task<LocalSourcesState> ReadLocalSourceStateAsync(IHostSession host)
    {
        try
        {
            LocalSourcesState state = await host.CallAsync<LocalSourcesState>("local_sources_get", new { });
            if (LocalSourceStateMatches(_expectedMode, state))
            {
                return state;
            }
            throw new HostFault("protocol_error");
        }
        catch (HostFault fault) when (!_personalLocal && (fault.Code is "unknown_operation" or "invalid_command"))
        {
            // Older hosts can still show the built-in demo source.
            return new LocalSourcesState("privacy_gate_pending", null);
        }
    }

    internal static bool LocalSourceStateMatches(string mode, LocalSourcesState state) =>
        (mode, state.State) switch
        {
            ("synthetic_only", "privacy_gate_pending") => state.SourceId is null,
            ("synthetic_only", "synthetic_test") or ("personal_local", "personal_local") =>
                state.SourceId is null || IsSourceUuid(state.SourceId),
            _ => false
        };

    private void UpdateLocalSourceControls(bool active)
    {
        bool choosing = active && CanEnroll(_localSources?.State) && _view is not null;
        var selected = SourcesList.SelectedItem as SourceRow;
        AddLocalSourceButton.IsEnabled = choosing && _localSources?.SourceId is null;
        ReconnectLocalSourceButton.IsEnabled = choosing && selected is { MetadataOnly: true } &&
            selected.SourceId == _localSources?.SourceId;
        ScanButton.Content = selected is { MetadataOnly: true } ? "メタデータを走査" : "索引を更新";
        LocalSourceGuidance.Text = _localSources switch
        {
            null => "ホストに接続すると登録の可否を確認できます。",
            { State: "privacy_gate_pending" } => "個人フォルダーの登録は無効です。合成デモの索引を利用できます。",
            { State: "personal_local" } when _view is null => "フォルダーを登録するにはプロジェクトを開いてください。",
            { State: "personal_local" } => "同期対象外でPCに保存したフォルダーを指定してください。ネットワーク共有とオンライン専用素材は対象外です。",
            _ when _view is null => "試験用フォルダーを登録するには、合成プロジェクトを開いてください。",
            _ => "許可された合成フォルダーのメタデータを登録・再接続できます。"
        };
    }

    private async void AddLocalSource(object sender, RoutedEventArgs args) => await ChooseLocalSourceAsync(null);

    private async void ReconnectLocalSource(object sender, RoutedEventArgs args)
    {
        if (SourcesList.SelectedItem is SourceRow { MetadataOnly: true } selected)
        {
            await ChooseLocalSourceAsync(selected.SourceId);
        }
    }

    private async Task ChooseLocalSourceAsync(string? sourceId)
    {
        if (!_ready || _busy || _closing || _view is null ||
            _localSources is not { } state || !CanEnroll(state.State) || state.SourceId != sourceId)
        {
            return;
        }
        bool reconnecting = sourceId is not null;
        await RunAsync(async () =>
        {
            string? directory = state.State == "personal_local"
                ? EnterPersonalSource(reconnecting)
                : ChooseSyntheticSource(reconnecting);
            if (directory is null)
            {
                ShowStatus("フォルダー選択を取り消しました。");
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
            string kind = state.State == "synthetic_test" ? "合成フォルダー" : "フォルダー";
            string title = reconnecting ? $"{kind}の再接続" : $"{kind}の登録";
            string message = $"「{proposal.DisplayName}」を保存元に{(reconnecting ? "再接続" : "登録")}します。\n"
                + "索引にファイル名、形式、属性を記録します。メタデータの走査は保存元画面から開始できます。"
                + (_personalLocal ? "\n画像本文の読み込みとサムネイル作成には別の確認が必要です。" : "");
            if (RunNativeDialog(() => MessageBox.Show(this, message, title, MessageBoxButton.OKCancel,
                    MessageBoxImage.Information, MessageBoxResult.Cancel)) != MessageBoxResult.OK || _closing)
            {
                ShowStatus("保存元の操作を取り消しました。");
                return;
            }

            LocalSourceResult result = await CallAsync<LocalSourceResult>("local_source_confirm",
                new { proposal.ConfirmationId });
            if (!IsSourceUuid(result.SourceId) || sourceId is not null && sourceId != result.SourceId)
            {
                throw new HostFault("protocol_error");
            }
            await LoadSourcesAsync(null, preferSource: result.SourceId);
            if (_localSources?.SourceId != result.SourceId)
            {
                throw new HostFault("protocol_error");
            }
            ShowStatus(reconnecting ? "保存元を再接続しました。メタデータを走査できます。"
                : "保存元を登録しました。メタデータを走査できます。");
        });
    }

    private string? ChooseSyntheticSource(bool reconnecting)
    {
        var dialog = new OpenFolderDialog
        {
            Title = reconnecting ? "再接続する合成フォルダーを選択" : "登録する合成フォルダーを選択",
            InitialDirectory = SourceDialogDirectory ?? "",
            Multiselect = false
        };
        return RunNativeDialog(() => dialog.ShowDialog(this)) == true ? dialog.FolderName : null;
    }

    private string? EnterPersonalSource(bool reconnecting)
    {
        var dialog = new Window
        {
            Owner = this, Title = reconnecting ? "写真フォルダーの再接続" : "写真フォルダーを追加",
            Width = 520, SizeToContent = SizeToContent.Height, ResizeMode = ResizeMode.NoResize,
            WindowStartupLocation = WindowStartupLocation.CenterOwner, ShowInTaskbar = false,
            FontFamily = FontFamily, FontSize = FontSize, Language = Language
        };
        var path = new TextBox { Margin = new Thickness(0, 8, 0, 12), MaxLength = 32767 };
        AutomationProperties.SetName(path, "写真フォルダーのパス");
        var cancel = new Button { Content = "取り消す", IsCancel = true };
        var next = new Button { Content = "確認へ", IsDefault = true, IsEnabled = false };
        path.TextChanged += (_, _) => next.IsEnabled = PersonalFolderPath(path.Text) is not null;
        next.Click += (_, _) => dialog.DialogResult = true;
        dialog.Loaded += (_, _) => path.Focus();
        dialog.Content = new StackPanel
        {
            Margin = new Thickness(20),
            Children =
            {
                new TextBlock
                {
                    Text = "同期対象外でPCに保存した写真フォルダーのフルパスを入力してください。",
                    TextWrapping = TextWrapping.Wrap
                },
                path,
                new WrapPanel { HorizontalAlignment = HorizontalAlignment.Right, Children = { cancel, next } }
            }
        };
        return RunNativeDialog(dialog.ShowDialog) == true ? PersonalFolderPath(path.Text) : null;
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
