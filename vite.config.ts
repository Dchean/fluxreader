import react from '@vitejs/plugin-react'
import { defineConfig } from 'vite'

// https://vite.dev/config/
export default defineConfig({
  plugins: [react()],
  optimizeDeps: {
    // tmp/ 下的审计与测试 HTML 不属于应用依赖图，不能参与冷启动扫描。
    entries: ['index.html'],
  },
  server: {
    // 固定端口 + 仅监听 localhost：Tauri devUrl 写死 5173（tauri.conf.json），
    // WebView2 解析 localhost 可能走 IPv4/IPv6 任一栈；host 限定回环后 dev server
    // 不再暴露给局域网（host: true 是全网卡监听），浏览器对解析出的两个回环
    // 地址会自动回退连接，strictPort 防止端口被占后静默漂移
    port: 5173,
    strictPort: true,
    host: 'localhost',
    watch: {
      // Windows + Tauri：cargo target 目录含数万构建产物且 .exe 文件被锁，
      // Vite watcher 会以 EBUSY 崩溃，必须整体忽略
      // 另外 tmp/ 同时承载本机审计证据、隔离数据根与 WebView2 profile：其中的
      // SQLite -wal 与 Edge profile 的 Cookies 会在运行期被独占持有，watcher
      // 撞上同样以 EBUSY 崩溃。整目录忽略（不参与应用依赖图）。
      ignored: [
        '**/src-tauri/target/**',
        '**/tmp/**',
        '**/.dev-data/**',
        '**/.dev-logs/**',
        '**/.agents/**',
      ],
    },
  },
  // Tauri 窗口内固定使用系统字体渲染，无需浏览器兼容性降级
  build: {
    target: 'chrome120',
  },
})
