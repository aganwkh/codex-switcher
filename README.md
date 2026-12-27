<p align="center">
  <img src="icons/128x128.png" alt="" width="76">
</p>
<h1 align="center">Codex 凭证切换台</h1>
<p align="center">
  <strong>Rust + Tauri 2 · Windows x64 · 单文件运行</strong><br>
  集中查看每个账号的额度和订阅周期，关窗后由 Rust 托盘进程提醒到期。
</p>
<p align="center">
  <a href="https://github.com/aganwkh/codex-switcher/releases/latest/download/Codex-Switcher-Windows-x64.zip"><strong>下载最新版 Windows x64</strong></a>
  · <a href="https://github.com/aganwkh/codex-switcher/releases">版本记录与校验值</a>
  · <a href="#实测占用">实测占用</a>
</p>

**下载包 3.3 MiB，主程序 9.8 MiB，关窗一分钟后实测工作集约 3.6 MiB。** 默认开启「关窗缩托盘」，点 × 就会卸载窗口并释放 WebView2。留在托盘里，右键仍能刷新额度、切换账号，左键随时打开面板。

**已安装 Windows 版 Codex 桌面端？** 切换台会自动查找桌面端自带的 CLI。检测成功后可直接登录和刷新额度，无需另外安装 CLI 或配置 PATH。

![Codex 凭证切换台深色界面，展示各账号的额度、订阅起止时间、剩余天数和到期提醒](docs/preview.png)

*上图使用虚构账号、模拟额度和订阅日期。第三方个人项目，与 OpenAI 无隶属关系。*

## 三步上手

1. **解压并运行。** [下载 ZIP](https://github.com/aganwkh/codex-switcher/releases/latest/download/Codex-Switcher-Windows-x64.zip)，双击 `codex-switcher.exe`。若没有显示窗口，请检查 [Microsoft Edge WebView2 Runtime](https://developer.microsoft.com/microsoft-edge/webview2/)。
2. **保存当前账号。** 已在本机登录且使用文件保存凭证时，点「导入当前登录账号」。还没有登录可直接进行下一步。
3. **添加自己的账号。** 点「添加账号」→「隔离 OAuth 登录」→「生成官方 OAuth 登录链接」，在浏览器完成授权。也可以选设备码登录。

**找不到 CLI 时怎么办？** 登录和刷新额度时，程序会向 Windows 查询当前用户安装的 `OpenAI.Codex` 包，在安装目录内查找 `app\resources\codex.exe`。桌面端不必保持运行。若找不到，程序会依次检查 PATH 中的绝对路径和 `%APPDATA%\npm`。仍然报错时，请更新桌面端，或安装支持 `app-server --stdio` 的[独立 Codex CLI](https://developers.openai.com/codex/cli/)。

**切换前请保存工作。** 点「切换」会写入当前 Codex 的 `auth.json`。请重新打开已经运行的桌面端或 CLI 会话。默认关闭自动重启，启用后可能强制关闭仍在运行的 Codex 相关进程。使用系统密钥库存储登录信息时，文件切换可能不会生效。

## 订阅周期和到期提醒

每行显示本期订阅的起止时间和剩余天数。点击「订阅起止时间」按到期先后排序，再点一次反向排序。日期按电脑本地时间显示，剩余天数按每 24 小时向上取整，不足一天显示小时，不足一小时显示分钟。

- **7 天内**显示黄色提醒，**3 天内**转为红色。点「只看提醒」可集中查看临近到期和本期已结束的账号。
- **窗口打开或留在托盘时**，进入 7 天、3 天、24 小时三个时段会尝试发送 Windows 通知。一次运行中，同一账号同一周期每档最多通知一次。启动时只提醒当前档，通知不含邮箱或别名。关闭额度自动刷新不影响提醒，完全退出程序后提醒停止。
- **日期来自本机凭证里的订阅记录**。鼠标悬停可查看记录的核对时间。读取日期无需联网或重新导入账号，不会改写账号库。缺少日期时显示「未提供」。续费后凭证可能尚未更新，「本期已结束」只表示已到记录中的结束时间，实际续订情况请以订阅页面为准。

## 日常使用

| 你想做什么 | 操作 |
| --- | --- |
| 查看 5 小时和每周剩余额度 | 按 `R` 并发刷新，查看各自的重置倒计时，也可设置定时刷新 |
| 找到某个账号 | 按 `/` 搜索别名或邮箱，按 `↑` `↓` 选中，按 `Enter` 切换 |
| 选择余量较多的账号 | 刷新后按 `B`，按可用状态和两档额度中较低的一项优先选择其他账号 |
| 更新程序 | 右键托盘图标选「退出程序」，下载新版替换 exe。账号库单独存放，请勿同时运行新旧版本 |

## 实测占用

v3.1.0 在 Windows 11 x64 上的本机测试。加载 5 个包含订阅记录的模拟账号，关闭额度自动刷新，保留到期提醒。用 psutil 每秒采样一次，取每种状态连续 10 次的中位数，包含本程序及其全部子进程。[查看采样数据](docs/memory.csv)

| 空闲状态 | WebView2 子进程 | 总工作集¹ | 独占物理内存² | 私有提交量 |
| --- | ---: | ---: | ---: | ---: |
| 主窗口打开 | 6 | 390.7 MiB | 106.2 MiB | 356.8 MiB |
| 关窗进入托盘 60 秒后 | **0** | **3.6 MiB** | **1.4 MiB** | 64.3 MiB |

¹ 总工作集按各进程 RSS 相加，共享页可能重复计算。关窗后程序会主动整理工作集。

² 独占物理内存按 USS 统计。私有提交量包含未驻留物理内存的部分。实际数值随系统、WebView2 版本及刷新活动变化，登录和刷新时还会短暂启动 Codex CLI。

## 凭证与隐私

- 默认凭证库在 `%USERPROFILE%\.codex-switcher`，可用 `CODEX_SWITCHER_HOME` 指定其他目录。新保存的凭证和切换前的备份使用 Windows DPAPI 加密，备份最多保留 20 份。账号索引 `accounts.json` 包含明文邮箱、别名和备注。
- 当前登录文件默认是 `%USERPROFILE%\.codex\auth.json`。设置了 `CODEX_HOME` 时以该目录为准。活动文件以及登录、查询时创建的临时文件可能包含明文令牌。程序会尝试清理临时目录，异常退出时可能有残留。
- 从列表移除账号不会注销当前登录，也不会删除已有备份。登录和额度请求由本机 Codex CLI 执行，请确认使用可信的 CLI 和服务地址。
- **分享时只发本仓库链接。** 请勿在 Issue、截图或聊天中公开登录链接、设备码、账号文件或凭证库。当前 Windows 程序未签名，可在 [Releases](https://github.com/aganwkh/codex-switcher/releases) 对照 `SHA256SUMS.txt` 校验 ZIP。

<details>
<summary><strong>从源码构建和发布</strong></summary>

在 Windows x64 上准备 Rust stable MSVC、Visual Studio C++ 生成工具、Windows SDK 和 PowerShell 7。前端静态资源已随源码提供。

```powershell
cargo test --release --locked
cargo build --release --locked
./package.ps1
```

程序输出到 `target/release/codex-switcher.exe`，分发包与校验值在 `dist/`。常规测试使用模拟数据。已装桌面端时，可运行 `cargo test --release --locked desktop_cli_initializes_with_an_empty_home -- --ignored`，用临时空目录验证内置 CLI 的实际发现和初始化。变更依赖时请同步核对[第三方声明](THIRD-PARTY-NOTICES.txt)。

维护者发布新版时，同步更新 `Cargo.toml` 和 `tauri.conf.json` 的版本号，运行 `cargo check` 更新并提交 `Cargo.lock`。推送到 `main` 后，在 [Actions → 发布 Windows 版](https://github.com/aganwkh/codex-switcher/actions/workflows/release.yml) 手动运行工作流。测试和构建成功后会创建版本标签并发布，首页的下载链接保持不变。

</details>
