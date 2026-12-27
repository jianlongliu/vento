# Ventox, the GPUI-based Linux client for Vento

> **Ventox is free software.** Source: https://github.com/jianlongliu/vento. If you paid for it, you were overcharged.
>
> **Ventox 是免费开源软件。** 源码：https://github.com/jianlongliu/vento。如果你为它付过钱，那就是被多收了。

A native Wayland remote desktop client for VNC, RDP and SPICE, written in Rust on [GPUI](https://gpui.rs). It provides a modern connection manager and session window while reusing the Vento backend implementations.

一个原生 Wayland 的 VNC、RDP、SPICE 远程桌面客户端，使用 Rust 与 [GPUI](https://gpui.rs) 编写；复用 Vento 的后端实现，提供现代的连接管理器和会话窗口。

The repository also contains the upstream Vento sources under `backends/`, the original egui client under `linux/`, and the Android sources under `app/`. The GPUI client lives in `linux-gpui/` and is the target of this fork's Linux releases.

仓库同时包含 `backends/` 下的 Vento 上游后端源码、`linux/` 下的原 egui 客户端，以及 `app/` 下的 Android 源码。GPUI 客户端位于 `linux-gpui/`，是这个 fork 的 Linux 发布目标。

## Project status / 项目状态

Ventox is an experimental VNC, RDP and SPICE client for Arch Linux and a vibe-coding project. Many features have not been verified in real-world use; treat it as work in progress.

Ventox 是一个面向 Arch Linux 的实验性 VNC、RDP、SPICE 客户端，也是一个 vibe coding 项目。大量功能尚未在真实环境中验证，请把它当作仍在进行中的作品。

## Install / 安装

Arch Linux packages are published on the releases page:

Arch Linux 安装包发布在 releases 页面：

```sh
sha256sum -c SHA256SUMS
pkexec pacman -U ventox-<version>-1-x86_64.pkg.tar.zst
```

The package installs:

安装后包含：

| Path / 路径 | Contents / 内容 |
| --- | --- |
| `/usr/bin/ventox` | Symlink to the application<br>应用入口的符号链接 |
| `/usr/lib/ventox/vento` | Application binary<br>应用主程序 |
| `/usr/lib/ventox/lib/` | TigerVNC, LibVNC and FreeRDP backend libraries<br>TigerVNC、LibVNC、FreeRDP 后端库 |
| `/usr/share/applications/dev.ventox.Ventox.desktop` | Launcher entry<br>启动器条目 |
| `/usr/share/icons/hicolor/512x512/apps/dev.ventox.Ventox.png` | Application icon<br>应用图标 |
| `/usr/share/licenses/ventox/` | License and third-party notices<br>许可证与第三方声明 |

## Usage / 用法

```sh
ventox                                   # connection manager / 连接管理器
ventox --connect 192.0.2.10:5900         # direct session, TigerVNC by default / 直接连接，默认 TigerVNC
ventox --backend libvnc --connect host:5900
ventox --backend freerdp --admin --connect 192.0.2.10:3389  # console session / 控制台会话
ventox --list-backends                   # backend versions / 后端版本
ventox --versions                        # app, toolkit, compiler and backend versions / 应用、工具链、编译器与后端版本
ventox --help
```

Available backends:

可用后端：

| Family / 类型 | Backends / 后端 |
| --- | --- |
| VNC | TigerVNC, LibVNC, Rust VNC |
| RDP | FreeRDP, IronRDP |
| SPICE | SPICE |
| RustDesk | Saved-connection type only; not wired up<br>仅保留连接类型，尚未接入 |

The connection manager supports saved connections grouped into sections, Quick Connect, a right-click menu with Connect, Edit, Pin to top (or Unpin) and Delete, and per-connection clipboard and keyboard options. Groups can be created, renamed and deleted from the Connections header and each group header; drag a machine card or sidebar row onto a group to move it, or onto Default to ungroup it. The editor can save changes without connecting. Deleting a group leaves its machines saved under Default. The S/M/L card-size slider in the bottom-right is remembered in Settings. Pinned connections sort first and show a bookmark badge on their card. FreeRDP connections also have an Admin session switch (`/admin`), which attaches to the console session. Passwords can be saved with the connection; they are encrypted at rest. Settings > Data can import or export connections; both use the system file picker (XDG desktop portal).

连接管理器支持保存连接、按分组分区显示、快速连接、Connect / Edit / Pin to top（或 Unpin）/ Delete 右键菜单，以及每个连接独立的剪贴板和键盘选项。分组可在 Connections 标题旁新建，并在每个分组标题上重命名或删除；把机器卡片或侧边栏条目拖到分组上即可移动，拖到 Default 即可取消分组。编辑器可以只保存不连接。删除分组不会删除机器，机器会回到 Default。右下角的 S/M/L 卡片尺寸滑杆会写入 Settings。置顶的连接排在最前，卡片上会显示书签角标。FreeRDP 连接另有 Admin session（`/admin`）开关，用于连接控制台会话。密码可以随连接保存，并以加密形式落盘。Settings > Data 可以导入或导出连接，两者都使用系统文件选择器（XDG desktop portal）。

In a session, `Ctrl+I` toggles the information panel. The floating toolbar has `Ctrl+Alt+Del` for Windows servers and a collapse chevron at its left edge; while collapsed, a top-centre chevron handle expands it again. The password prompt takes focus automatically; Enter submits and Escape cancels. A server key is pinned on first Trust (TigerVNC RSA-AES host keys included): a matching key connects silently, a changed key is asked about again, and anonymous TLS with no fingerprint is asked every time.

会话中按 `Ctrl+I` 切换信息面板。浮动工具栏带 `Ctrl+Alt+Del`（适合 Windows Server）和左缘的折叠箭头；这样收起后，顶部中间的箭头把手可重新展开。密码提示会自动获得焦点；回车提交，Esc 取消。服务器 key 在首次 Trust 时固定（TigerVNC RSA-AES host key 同样适用）：匹配的 key 静默连接，key 变了会再次询问；没有指纹的匿名 TLS 仍每次询问。

## Configuration / 配置

| File / 文件 | Contents / 内容 |
| --- | --- |
| `~/.local/share/vento/connections.json` | Saved connections<br>保存的连接 |
| `~/.local/share/vento/settings.json` | Theme choice, card size and new-connection defaults<br>主题选择、卡片尺寸与新连接默认选项 |
| `~/.local/share/vento/secrets.json` | AES-256-GCM encrypted passwords<br>AES-256-GCM 加密密码 |
| `~/.local/share/vento/password.key` | Local encryption key, mode 0600<br>本地加密密钥，权限 0600 |
| `~/.local/state/vento/` | Backend session state, including known hosts<br>后端会话状态，包括 known hosts |

`connections.json` records each connection's protocol, address, username, group, clipboard options, keyboard-grab option, pinned flag and whether its password is saved. It also stores the ordered group list, including empty groups. Last-used remains a runtime-only field and is not persisted.

`connections.json` 记录每个连接的协议、地址、用户名、分组、剪贴板选项、键盘抓取选项、置顶标记，以及是否保存密码；文件同时保存分组顺序，包括空分组。最近使用时间仍属于运行时字段，不会落盘。

Exporting from Settings > Data writes the same versioned JSON schema as `connections.json` to the chosen path, including the group list; passwords are never included. Import merges by protocol, host and port, skips entries that already exist, adds groups by name, and restores the pinned flag and group of imported connections.

从 Settings > Data 导出的文件使用与 `connections.json` 相同的带版本号 JSON 结构，写入所选路径，并包含分组列表；绝不包含密码。导入按协议、主机和端口合并，跳过已存在的条目，按名称合并分组，并恢复导入连接的置顶标记与分组。

Passwords are stored separately from the connection list. `password.key` is generated locally on first use and is never included in the repository or package. Removing the key makes previously saved passwords undecryptable; the client then asks for the password again.

密码与连接列表分开存储。`password.key` 在首次使用时于本地生成，不会进入仓库或安装包。删除该密钥后，之前保存的密码将无法解密，客户端会重新询问密码。

### Themes / 主题

| Choice / 选择 | Source / 来源 |
| --- | --- |
| Auto | omarchy's matugen output at `~/.local/state/omarchy/current/theme/colors.toml`; falls back to the system light/dark preference<br>读取 omarchy 的 matugen 输出；不存在时跟随系统日夜 |
| System | System light/dark preference with Catppuccin<br>跟随系统日夜，使用 Catppuccin |
| Latte | Catppuccin Latte |
| Mocha | Catppuccin Mocha |

The theme and the default clipboard/keyboard options for new connections are changed in Settings.

主题和新连接的默认剪贴板/键盘选项在 Settings 中修改。

## Build from source / 从源码构建

```sh
./linux-gpui/scripts/setup-backends.sh release
cd linux-gpui
cargo build --release --locked
```

`scripts/setup-backends.sh` performs the submodule, patch and library steps together. The C backend libraries are loaded at run time from `lib/` beside the binary. LibVNC and TigerVNC are prebuilt from the upstream Vento release; FreeRDP is built from `backends/` by the GPUI build script so the fork's console-session and H.264 changes are included.

`scripts/setup-backends.sh` 会一次性完成子模块、补丁和库的准备工作。C 后端库在运行时从二进制旁的 `lib/` 加载。LibVNC 与 TigerVNC 使用上游 Vento 发布的预编译库；FreeRDP 由 GPUI 构建脚本从 `backends/` 源码编译，以包含本 fork 的 console session 与 H.264 改动。

Build requirements on Arch Linux: Rust, Cargo, Clang/libclang, pkgconf, Meson, Ninja, NASM, freetype2, fontconfig, Wayland and libxkbcommon development files.

Arch Linux 构建依赖：Rust、Cargo、Clang/libclang、pkgconf、Meson、Ninja、NASM、freetype2、fontconfig、Wayland 和 libxkbcommon 开发文件。

## Known limitations / 已知限制

- **Wayland only.** X11 is not a target of the GPUI client.

  仅支持 Wayland；X11 不是 GPUI 客户端的目标。

- **Remote frames are uploaded through GPUI as CPU images.** A DMA-BUF/GPU path is not implemented.

  远程帧通过 GPUI 以 CPU 图像上传；尚未实现 DMA-BUF/GPU 零拷贝路径。

- **Grab keyboard prevents the client's own shortcuts from intercepting keys.** Full Wayland shortcut inhibition (`zwp_keyboard_shortcuts_inhibit_v1`) is not implemented by the GPUI platform layer, so compositor shortcuts are not captured.

  抓取键盘只能阻止客户端自己的快捷键拦截按键；GPUI 平台层尚未实现完整的 Wayland 快捷键抑制协议，因此合成器的全局快捷键仍不会被捕获。

- **RustDesk requires a locally built FFmpeg/dav1d and is not wired up.**

  RustDesk 需要本地构建 FFmpeg/dav1d，目前尚未接入。

- **The Android app is not part of this fork's release process.**

  Android 应用不属于这个 fork 的发布流程。

- **Ventox does not probe saved hosts for reachability.** There is no online indicator because no reachability check runs.

  Ventox 不会探测已保存主机的可达性。由于没有可达性检查，因此不显示在线状态。

## Uninstall / 卸载

```sh
pacman -Rns ventox
rm -rf ~/.local/share/vento ~/.local/state/vento
```

## License / 许可

GPL-3.0-or-later. The Ventox name and official branding are covered by `TRADEMARK.md`. Third-party components and their license texts are listed in `linux-gpui/THIRD_PARTY_LICENSES.md` and installed under `/usr/share/licenses/ventox/`.

GPL-3.0-or-later。Ventox 名称与官方标识的使用规则见 `TRADEMARK.md`。第三方组件及其许可证文本列在 `linux-gpui/THIRD_PARTY_LICENSES.md`，并安装到 `/usr/share/licenses/ventox/`。
