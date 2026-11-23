using System.Windows;
using Microsoft.Win32;

namespace Momentia.Desktop;

public partial class MainWindow
{
    private LocalSourcesState? _localSources;
    internal string? SourceDialogDirectory { private get; init; }

    private async Task<LocalSourcesState> LocalSourceStateAsync()
    {
        try
        {
            LocalSourcesState state = await CallAsync<LocalSourcesState>("local_sources_get", new { });
            if (state.State == "privacy_gate_pending" && state.SourceId is null ||
                state.State == "synthetic_test" && (state.SourceId is null || IsSourceUuid(state.SourceId)))
            {
                return state;
            }
            throw new HostFault("protocol_error");
        }
        catch (HostFault fault) when (fault.Code is "unknown_operation" or "invalid_command")
        {
            // Older hosts can still show the built-in demo source.
            return new LocalSourcesState("privacy_gate_pending", null);
        }
    }

    private void UpdateLocalSourceControls(bool active)
    {
        bool choosing = active && _localSources?.State == "synthetic_test" && _view is not null;
        var selected = SourcesList.SelectedItem as SourceRow;
        AddLocalSourceButton.IsEnabled = choosing && _localSources?.SourceId is null;
        ReconnectLocalSourceButton.IsEnabled = choosing && selected is { MetadataOnly: true };
        ScanButton.Content = selected is { MetadataOnly: true } ? "メタデータを走査" : "索引を更新";
        LocalSourceGuidance.Text = _localSources switch
        {
            null => "ホストに接続すると登録の可否を確認できます。",
            { State: "privacy_gate_pending" } => "個人フォルダーの登録は無効です。合成デモの索引を利用できます。",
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
            _localSources is not { State: "synthetic_test" } state || state.SourceId != sourceId)
        {
            return;
        }
        bool reconnecting = sourceId is not null;
        var dialog = new OpenFolderDialog
        {
            Title = reconnecting ? "再接続する合成フォルダーを選択" : "登録する合成フォルダーを選択",
            InitialDirectory = SourceDialogDirectory ?? "",
            Multiselect = false
        };
        await RunAsync(async () =>
        {
            if (RunNativeDialog(() => dialog.ShowDialog(this)) != true)
            {
                ShowStatus("フォルダー選択を取り消しました。");
                return;
            }
            LocalSourceProposal proposal = await CallAsync<LocalSourceProposal>("local_source_prepare",
                new { directory = dialog.FolderName, reconnect_source_id = sourceId });
            string expected = reconnecting ? "reconnect" : "register";
            if (proposal.Intent != expected || !IsSourceUuid(proposal.ConfirmationId) ||
                proposal.DisplayName.Length is < 1 or > 260 ||
                proposal.DisplayName.IndexOfAny(['\\', '/', '\r', '\n', '\0']) >= 0)
            {
                throw new HostFault("protocol_error");
            }
            string title = reconnecting ? "合成フォルダーの再接続" : "合成フォルダーの登録";
            string message = $"「{proposal.DisplayName}」を保存元に{(reconnecting ? "再接続" : "登録")}します。\n"
                + "索引に記録する内容はファイル名、形式、属性です。走査は保存元画面から開始できます。";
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

    private static bool IsSourceUuid(string value) => Guid.TryParseExact(value, "D", out _);
}
