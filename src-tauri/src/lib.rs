// pub 供集成测试（tests/）直接复用数据层与抓取管线
pub mod ai;
pub mod ai_segments;
pub mod commands;
pub mod connection_suggestion;
pub mod contract;
pub mod credentials;
pub mod diagnostics;
pub mod endpoint_resolve;
pub mod error;
pub mod extraction;
pub mod fever;
pub mod greader;
mod image_requests;
pub mod ingestion;
pub mod media;
pub mod navigation;
pub mod opml;
pub mod sanitize;
pub mod scheduler;
pub mod services;
pub mod state;
pub mod storage;
pub mod sync;
mod sync_http;

// 冷启动窗口恢复（OPT-015）：仅本 crate 使用，不进集成测试公共面
mod window_startup;

use std::path::PathBuf;
use tauri::{
    menu::{Menu, MenuItem},
    tray::TrayIconBuilder,
    Emitter, Manager,
};

/// 主窗口显示并聚焦（托盘恢复/二实例唤起共用）
fn show_main_window(app: &tauri::AppHandle) {
    if let Some(win) = app.get_webview_window("main") {
        let _ = win.show();
        let _ = win.unminimize();
        let _ = win.set_focus();
    }
}

/// 读取 closeToTray 设置（缺省 true：关闭即最小化到托盘）
async fn read_close_to_tray(db: &std::sync::Arc<tokio::sync::Mutex<rusqlite::Connection>>) -> bool {
    /* TASK-068：收口为类型化助手（默认值语义不变） */
    state::database_work(db.clone(), |conn| {
        Ok(crate::storage::repo::settings::app_settings_bool(
            conn,
            "closeToTray",
            true,
        )?)
    })
    .await
    .unwrap_or(true)
}

/// 首次关闭询问是否已展示过（app_settings.closePromptShown，缺省 false）
async fn read_close_prompt_shown(
    db: &std::sync::Arc<tokio::sync::Mutex<rusqlite::Connection>>,
) -> bool {
    /* TASK-068：收口为类型化助手（默认值语义不变） */
    state::database_work(db.clone(), |conn| {
        Ok(crate::storage::repo::settings::app_settings_bool(
            conn,
            "closePromptShown",
            false,
        )?)
    })
    .await
    .unwrap_or(false)
}

/// 前端收到 `app:close-ask` 事件后回执确认已接管关闭询问弹窗（按 `requestId` 精确匹配）。
#[tauri::command]
fn app_ack_close(
    state: tauri::State<'_, state::AppState>,
    request_id: String,
) -> crate::error::AppResult<()> {
    let tx = state
        .close_ask_acks
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .remove(&request_id);
    if let Some(tx) = tx {
        let _ = tx.send(());
    }
    Ok(())
}

/// 用户在首次关闭询问弹窗里做出选择：
/// remember=true → 持久化 closeToTray + closePromptShown（此后不再问）；
/// remember=false → 仅本次生效（下次关闭再问）。
#[tauri::command]
async fn resolve_close(
    app: tauri::AppHandle,
    action: String,
    remember: bool,
) -> crate::error::AppResult<()> {
    let to_tray = action == "tray";
    let db = app.state::<state::AppState>().db.clone();
    if remember {
        state::database_work(db, move |conn| {
            crate::commands::apply_app_settings_patch(
                conn,
                &serde_json::json!({"closeToTray":to_tray,"closePromptShown":true}),
            )?;
            Ok(())
        })
        .await?;
    }
    if let Some(win) = app.get_webview_window("main") {
        if to_tray {
            let _ = win.hide();
        } else {
            app.exit(0);
        }
    }
    Ok(())
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    // OPT-017D：封面补全的终止信号。RunEvent::Exit 时触发（见 `.run` 回调）——
    // 后台循环收到信号即停发新请求并退出，不残留任务。
    let cover_shutdown = scheduler::ShutdownToken::new();
    let setup_shutdown = cover_shutdown.clone();
    let exit_pending = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let exit_ready = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));

    let mut context = tauri::generate_context!();
    let isolated_data_root =
        cfg!(debug_assertions) && std::env::var_os("FLUXREADER_DATA_ROOT").is_some();
    let repo_root = if cfg!(debug_assertions) {
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .map(PathBuf::from)
    } else {
        None
    };
    let debug_app_dir = if cfg!(debug_assertions) {
        match std::env::var_os("FLUXREADER_DATA_ROOT") {
            Some(root) => Some(PathBuf::from(root)),
            None => repo_root.as_ref().map(|root| root.join(".dev-data")),
        }
    } else {
        None
    };
    let debug_wv2_dir = if cfg!(debug_assertions) {
        match std::env::var_os("WEBVIEW2_USER_DATA_FOLDER") {
            Some(folder) => Some(PathBuf::from(folder)),
            None => debug_app_dir.as_ref().map(|dir| dir.join("webview2")),
        }
    } else {
        None
    };
    if cfg!(debug_assertions) {
        if std::env::var_os("WEBVIEW2_USER_DATA_FOLDER").is_none() {
            if let Some(ref wv2_dir) = debug_wv2_dir {
                let _ = std::fs::create_dir_all(wv2_dir);
                std::env::set_var("WEBVIEW2_USER_DATA_FOLDER", wv2_dir);
            }
        }
        // debug 构建改为在 setup 内显式注入隔离 data_directory 创建 main 窗口，
        // 避免 Tauri 默认解析并 create_dir_all(%LOCALAPPDATA%\com.fluxreader.app\)；
        // 仅改 create=false，不移除配置条目，确保 navigation 等策略仍识别 main。
        for window_cfg in context.config_mut().app.windows.iter_mut() {
            if window_cfg.label == "main" {
                window_cfg.create = false;
            }
        }
    }

    let mut builder = tauri::Builder::default()
        // 单实例：二实例启动 → 聚焦既有窗口后自行退出。必须第一个注册。
        .plugin(tauri_plugin_single_instance::init(|app, _argv, _cwd| {
            show_main_window(app);
        }));

    // 日志插件在 Builder 链（.setup() 之前）注册，确保 Tauri/Wry 创建主窗口阶段
    // 产生的任何 log::error! 均可见；所有 debug 分支显式覆盖 targets，绝不落默认 LogDir。
    if cfg!(debug_assertions) {
        let mut log_builder = tauri_plugin_log::Builder::default().level(log::LevelFilter::Info);
        if !isolated_data_root {
            if let Some(root) = repo_root.as_ref() {
                let log_dir = root.join(".dev-logs");
                let _ = std::fs::create_dir_all(&log_dir);
                log_builder = log_builder.targets([
                    tauri_plugin_log::Target::new(tauri_plugin_log::TargetKind::Stdout),
                    tauri_plugin_log::Target::new(tauri_plugin_log::TargetKind::Folder {
                        path: log_dir,
                        file_name: None,
                    }),
                ]);
            } else {
                log_builder = log_builder.targets([tauri_plugin_log::Target::new(
                    tauri_plugin_log::TargetKind::Stdout,
                )]);
            }
        } else {
            log_builder = log_builder.targets([tauri_plugin_log::Target::new(
                tauri_plugin_log::TargetKind::Stdout,
            )]);
        }
        builder = builder.plugin(log_builder.build());
    }

    // 窗口状态记忆：尺寸/位置/最大化跨启动保留。
    // OPT-015：main 跳过插件的初始自动恢复——冷启动恢复统一由 setup 里
    // window_startup 模块一次性执行（窗口已创建未展示时恢复几何再显式
    // 显示），防止「插件先恢复/显示 → Rust 再恢复」的二次跳动；
    // 插件生命周期核对与时序依据见 window_startup.rs 头注与 Note。
    let mut window_state_builder =
        tauri_plugin_window_state::Builder::default().skip_initial_state("main");
    if let Some(ref dev_dir) = debug_app_dir {
        let _ = std::fs::create_dir_all(dev_dir);
        window_state_builder = window_state_builder.with_filename(
            dev_dir
                .join(".window-state.json")
                .to_string_lossy()
                .into_owned(),
        );
    }

    let setup_app_dir = debug_app_dir.clone();
    let setup_wv2_dir = debug_wv2_dir.clone();

    builder
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_dialog::init())
        .plugin(navigation::init())
        .plugin(window_state_builder.build())
        // 开机自启：Windows 注册表 Run 键（设置页开关控制）
        .plugin(tauri_plugin_autostart::init(
            tauri_plugin_autostart::MacosLauncher::LaunchAgent,
            None,
        ))
        // 系统通知：新文章到达时 Windows toast（scheduler 触发）
        .plugin(tauri_plugin_notification::init())
        .setup(move |app| {
            if cfg!(debug_assertions) {
                let main_cfg = app
                    .config()
                    .app
                    .windows
                    .iter()
                    .find(|w| w.label == "main")
                    .cloned()
                    .ok_or_else(|| "配置缺少 main 主窗口定义".to_string())?;
                let mut win_builder =
                    tauri::WebviewWindowBuilder::from_config(app.handle(), &main_cfg)?;
                if let Some(ref wv2_dir) = setup_wv2_dir {
                    std::fs::create_dir_all(wv2_dir)?;
                    win_builder = win_builder.data_directory(wv2_dir.clone());
                }
                win_builder
                    .build()
                    .map_err(|e| format!("创建主窗口失败：{e}"))?;
            }

            // OPT-015：主窗口已创建、尚未展示（tauri.conf.json visible:false）。
            // 先校验原生 HWND 可用（杜绝 Wry 静默失败留下无窗僵尸进程），
            // 再在窗口不可见时完成几何恢复（排除 VISIBLE）并显式显示——不 sleep、
            // 不等待前端网络/正文装载。
            let win = app
                .get_webview_window("main")
                .ok_or_else(|| "主窗口未创建（main 不存在）".to_string())?;
            win.hwnd().map_err(|e| {
                format!("主窗口原生句柄不可用（WebView2 或窗口创建失败，详见上方日志）：{e}")
            })?;
            if let Err(e) = window_startup::restore_and_show(&win) {
                log::error!("window-startup: {e}");
            }

            // 数据库放应用数据目录（%APPDATA%\com.fluxreader.app\）；
            // %LOCALAPPDATA%\com.fluxreader.app 是 WebView profile，不含主库。
            // P3（2026-09-22 复查）：这两行此前是 `.expect(...)`——与 :140 托盘图标
            // 已修的同类问题：取不到应用数据目录、或数据库被占用/损坏时，会**直接 panic
            // 导致启动即崩**，且用户只看到进程消失、没有任何可操作的提示。
            // 改为返回带上下文的错误：Tauri 会把 setup 的错误报告出来，日志里能看到根因。
            let default_app_dir = || -> Result<PathBuf, String> {
                app.path()
                    .app_data_dir()
                    .map_err(|e| format!("无法确定应用数据目录（app_data_dir 不可用）：{e}"))
            };
            /* 开发与测试专用覆盖：debug 构建优先读 FLUXREADER_DATA_ROOT（供并发测试与隔离验证），
            未设置时默认落入仓库根 `.dev-data/`，杜绝 `tauri dev` 触碰用户真实资料库；
            发布构建忽略一切开发隔离分支，始终使用系统应用数据目录。备份目录由 db 路径推导，自动跟随。 */
            let app_dir: PathBuf = match setup_app_dir {
                Some(dir) if cfg!(debug_assertions) => dir,
                _ => default_app_dir()?,
            };
            std::fs::create_dir_all(&app_dir)?;
            if diagnostics::install(&app_dir.join("diagnostics")).is_err() {
                log::warn!("无法创建同步诊断目录");
            }
            // The new format has its own data space. Never rewrite or delete the old DB,
            // including its WAL/SHM files, just because legacy migration is unsupported.
            let db_path = app_dir.join(storage::DB_FILE_NAME);
            let announce_new_space = !db_path.exists()
                && (app_dir.join("fluxreader.db").exists()
                    || app_dir.join("fluxreader-v2.db").exists());
            let conn = storage::open(&db_path)
                .map_err(|e| format!("打开数据库失败（{}）：{e}", db_path.display()))?;
            if announce_new_space {
                storage::repo::settings::set(&conn, "startup_data_notice", "已启用新版数据空间。旧版订阅和文章未导入，原旧库文件完整保留在应用数据目录；可继续在新版添加订阅或恢复新版备份。")?;
            }
            let initial_sync_mode =
                storage::repo::settings::app_settings_str(&conn, "syncMode", "follow_remote")
                    .unwrap_or_else(|_| "follow_remote".to_string());
            let http = ingestion::build_client(30);
            // SMTC 媒体控制线程（失败降级为 inactive，不影响播放）
            let media = media::spawn_media_thread(app.handle());

            app.manage(state::AppState::new(conn, http, media));
            sync::runtime::init_events(app.handle().clone());

            // TASK-124：sync-queue-changed 事件目标注册（本地入队提交 / 推送确认·
            // 失败 / 认证·网络阻塞后发，前端 pill/摘要卡实时跟随）。集成测试不注册
            // → 发射点 no-op，既有 sync 引擎测试零影响。
            sync::init_queue_event_target(app.handle().clone());
            // OPT-009 B3：subscription-outbox-changed 事件目标注册（订阅写回
            // 入队/确认/失败/local_only 标记后发，设置页持久回执即时跟随）。
            sync::init_subscription_event_target(app.handle().clone());
            // W3-1：同步会话缓存启用（键 = 账号身份+代际，TTL 10 分钟，401 回落
            // 由 sync 引擎入口承担）。未注册时引擎与无缓存行为一致（集成测试不注册）。
            sync::init_session_cache();

            // 后台刷新调度循环（读 app_settings 的 autoRefresh/refreshInterval）
            scheduler::spawn_scheduler(app.handle().clone());
            // 封面后台补全（摘要型源 og:image 兜底，低优先级；退出可终止）
            scheduler::spawn_cover_backfill(app.handle().clone(), setup_shutdown.clone());

            // 系统托盘：显示/刷新/退出。刷新文案跟随 syncMode（follow_remote = 本地源），
            // 设置页切换模式时由 commands::patch_app_settings 就地更新。
            let show = MenuItem::with_id(app, "show", "显示 FluxReader", true, None::<&str>)?;
            let refresh = MenuItem::with_id(
                app,
                "refresh",
                scheduler::refresh_all_menu_label(&initial_sync_mode),
                true,
                None::<&str>,
            )?;
            scheduler::register_tray_refresh_item(refresh.clone());
            let quit = MenuItem::with_id(app, "quit", "退出", true, None::<&str>)?;
            let menu = Menu::with_items(app, &[&show, &refresh, &quit])?;
            let mut tray = TrayIconBuilder::with_id("main-tray");
            // P3[12]（REQ-104）：此前是 `app.default_window_icon().unwrap()`——打包配置
            // 若缺少窗口图标（或平台拿不到），这里会**直接 panic 导致应用启动即崩**
            // （托盘只是锦上添花，不该拖垮启动）。改为有则设、无则跳过并留 warn。
            match app.default_window_icon() {
                Some(icon) => tray = tray.icon(icon.clone()),
                None => log::warn!("tray: 未取得默认窗口图标，托盘将使用系统默认图标"),
            }
            tray.menu(&menu)
                .show_menu_on_left_click(false)
                .on_menu_event(|app, event| match event.id.as_ref() {
                    "show" => show_main_window(app),
                    "refresh" => {
                        // 复用调度器的全量刷新路径：按 syncMode 抓全部来源或
                        // 排除服务端来源，并广播事件。
                        let app = app.clone();
                        tauri::async_runtime::spawn(async move {
                            let state = app.state::<state::AppState>();
                            let db = state.db.clone();
                            let http = state.http.clone();
                            let (n, f) = match scheduler::refresh_all(&db, &http).await {
                                Ok(summary) => summary,
                                Err(error) => {
                                    log::error!("tray: 托盘刷新失败: {error}");
                                    return;
                                }
                            };
                            let _ = app.emit(
                                contract::LIBRARY_UPDATED_EVENT,
                                contract::LibraryUpdatedPayload::FeedRefresh {
                                    new_articles: n as u32,
                                    failed_feeds: f as u32,
                                },
                            );
                        });
                    }
                    "quit" => {
                        app.exit(0);
                    }
                    _ => {}
                })
                .on_tray_icon_event(|tray, event| {
                    // 左键单击托盘图标 → 显示主窗口
                    if let tauri::tray::TrayIconEvent::Click {
                        button: tauri::tray::MouseButton::Left,
                        button_state: tauri::tray::MouseButtonState::Up,
                        ..
                    } = event
                    {
                        show_main_window(tray.app_handle());
                    }
                })
                .build(app)?;

            Ok(())
        })
        .on_window_event(|window, event| {
            // W3-3：窗口获得焦点 → 触发一次聚焦同步（60s 节流；autoSync 开启
            // 且有凭据时执行）：states lane 走 sync_states_now，内容/订阅 lane 走
            // outbox 写回 + states_phase/发现——两条 lane 并发（不是一条串联链），
            // 与后台自动同步同源，不改按配置间隔的既有周期节奏。
            if let tauri::WindowEvent::Focused(true) = event {
                if window.label() == "main" {
                    scheduler::on_window_focused(window.app_handle().clone());
                }
            }
            // 关闭按钮：首次关闭询问（closePromptShown 未置位 → 弹窗让用户选）；
            // 已选过 → 直接按 closeToTray 设置走（隐藏到托盘 / 退出）
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                let app = window.app_handle().clone();
                let win = window.clone();
                api.prevent_close();
                tauri::async_runtime::spawn(async move {
                    let db = app.state::<state::AppState>().db.clone();
                    if !read_close_prompt_shown(&db).await {
                        // 首次：前端弹选择对话框（选完调 resolve_close 执行）。
                        // 10s 兜底：前端监听失败/重载中没调 app_ack_close → 按默认（托盘）
                        // 执行——绝不出现"窗口关不掉"的僵尸态。
                        let state = app.state::<state::AppState>();
                        let seq = state
                            .close_ask_seq
                            .fetch_add(1, std::sync::atomic::Ordering::Relaxed)
                            + 1;
                        let request_id = format!("close-{seq}");
                        let (tx, rx) = tokio::sync::oneshot::channel::<()>();
                        state
                            .close_ask_acks
                            .lock()
                            .unwrap_or_else(|e| e.into_inner())
                            .insert(request_id.clone(), tx);
                        let _ = app.emit(
                            contract::APP_CLOSE_ASK_EVENT,
                            contract::AppCloseAskPayload {
                                request_id: request_id.clone(),
                            },
                        );
                        let acked = tokio::time::timeout(
                            std::time::Duration::from_secs(contract::CLOSE_ASK_ACK_TIMEOUT_SECS),
                            rx,
                        )
                        .await
                        .is_ok();
                        state
                            .close_ask_acks
                            .lock()
                            .unwrap_or_else(|e| e.into_inner())
                            .remove(&request_id);
                        if !acked {
                            log::warn!("close-ask 无前端确认，10s 兜底按默认（托盘）执行");
                            let _ = win.hide();
                        }
                        return;
                    }
                    if read_close_to_tray(&db).await {
                        let _ = win.hide();
                    } else {
                        app.exit(0);
                    }
                });
            }
        })
        .invoke_handler(tauri::generate_handler![
            // 应用启动与关闭询问
            commands::app_bootstrap,
            app_ack_close,
            resolve_close,
            // 分类
            commands::list_folders,
            commands::create_folder,
            commands::rename_folder,
            commands::delete_folder,
            commands::update_folder_layout,
            commands::set_folder_collapsed,
            commands::set_folder_ai_modes,
            // 订阅源
            commands::list_feeds,
            commands::list_article_sources,
            commands::add_feed,
            commands::delete_feed,
            commands::update_feed,
            commands::update_feed_layout,
            commands::set_feed_ai_modes,
            commands::refresh_feed,
            // 条目与计数
            commands::get_article,
            commands::get_articles,
            commands::get_article_updates,
            commands::list_article_member_ids,
            commands::report_broken_cover,
            commands::search_articles,
            commands::set_read,
            commands::set_read_bulk,
            commands::set_starred,
            commands::counts_snapshot,
            commands::refresh_all_feeds,
            commands::extract_fulltext,
            // 设置、维护、备份、图片与更新
            commands::get_app_settings,
            commands::patch_app_settings,
            commands::retention_retry,
            commands::create_database_backup,
            commands::check_for_updates,
            commands::fetch_image,
            commands::cancel_image,
            commands::cache_cleanup,
            // 远端同步
            commands::sync_test,
            commands::sync_save,
            sync::runtime::sync_run,
            commands::sync_retry_expired,
            commands::sync_disconnect,
            commands::sync_local_feeds,
            commands::sync_status,
            commands::sync_queue_stats,
            commands::subscription_capabilities,
            commands::subscription_outbox_stats,
            commands::sync_pending_connection,
            commands::sync_dismiss_pending_connection,
            // AI 引擎
            commands::save_ai_config,
            commands::get_ai_config,
            commands::ai_list_models,
            commands::ai_summarize,
            commands::ai_translate,
            commands::ai_cache_check,
            commands::ai_clear_cache,
            // OPML、SMTC 与便携备份
            commands::opml_import,
            commands::opml_export,
            media::media_update_full,
            media::media_stop,
            services::portable::choose_portable_backup_file,
            services::portable::export_portable_backup,
            services::portable::preview_portable_backup,
            services::portable::restore_portable_backup,
        ])
        .build(context)
        .expect("error while running tauri application")
        .run(move |app, event| {
            use std::sync::atomic::Ordering;
            if let tauri::RunEvent::ExitRequested { api, code, .. } = &event {
                if !exit_ready.load(Ordering::Acquire) {
                    api.prevent_exit();
                    if !exit_pending.swap(true, Ordering::AcqRel) {
                        cover_shutdown.trigger();
                        let runtime = app
                            .try_state::<state::AppState>()
                            .map(|state| state.sync_runtime.clone());
                        if let Some(runtime) = &runtime {
                            runtime.stop();
                        }
                        let app = app.clone();
                        let ready = exit_ready.clone();
                        let code = code.unwrap_or(0);
                        tauri::async_runtime::spawn(async move {
                            let drained = match runtime {
                                Some(runtime) => {
                                    runtime
                                        .drain(std::time::Duration::from_secs(
                                            contract::EXIT_DRAIN_TIMEOUT_SECS,
                                        ))
                                        .await
                                }
                                None => true,
                            };
                            diagnostics::record(
                                0,
                                "shutdown",
                                if drained { "stopped" } else { "timeout" },
                                None,
                            );
                            ready.store(true, Ordering::Release);
                            app.exit(code);
                        });
                    }
                }
            }
            // OPT-017D：应用退出前触发封面补全终止信号（循环停发新请求、
            // 在途请求取消、子任务随 round 返回结束）。
            if matches!(event, tauri::RunEvent::Exit) {
                cover_shutdown.trigger();
                if let Some(state) = app.try_state::<state::AppState>() {
                    state.sync_runtime.stop();
                }
            }
        });
}
