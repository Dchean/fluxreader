import { api, extractError } from './api';
import { useAppStore } from '../store';

/** 共享 OPML 导入流程（空资料库 4 路引导与设置页订阅管理共用）。
 *  导入属于结构性变更，必须传 `{ recapture: true }` 重新捕获当前阅读会话成员。 */
export async function importOpmlFile(file: File): Promise<void> {
  const { showToast, reloadFromBackend } = useAppStore.getState();
  try {
    const content = await file.text();
    const result = await api.opmlImport(content);
    if (!result) {
      showToast('演示模式不支持导入');
      return;
    }
    showToast(
      `OPML 导入完成：新增 ${result.imported} 个源${result.skipped > 0 ? `，跳过 ${result.skipped} 个已存在` : ''}`,
    );
    await reloadFromBackend({ recapture: true });
  } catch (err) {
    showToast(`OPML 导入失败：${extractError(err)}`);
  }
}
