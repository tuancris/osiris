<p align="center">
  <img src="assets/osiris.png" alt="Osiris" height="96">
</p>

<h1 align="center">Osiris</h1>

<p align="center">
  IDE native theo phong cách IntelliJ, viết bằng Rust.<br>
  Windows: <b>Rust + Win32</b> · macOS: <b>Rust + AppKit</b> · Không WebView, không JavaScript.
</p>

---

## Osiris là gì

Osiris được cải tiến từ [OpenIDEA](https://github.com/l0ng-ai/openidea), một IDE mã nguồn mở
mang cách làm việc của IntelliJ IDEA (keymap, tool window, Search Everywhere) sang lõi Rust.

OpenIDEA đã nhẹ hơn IntelliJ rất nhiều, nhưng giao diện của nó vẫn là React/TypeScript chạy trong
WebView (Tauri). Khi chạy code, riêng các tiến trình WebView đã tốn vài trăm MB RAM. Osiris giữ
nguyên logic và giao diện Islands của OpenIDEA nhưng **đổi kiến trúc để giảm RAM xuống mức thấp nhất
có thể**:

| | OpenIDEA | Osiris |
|---|---|---|
| Giao diện | React + CodeMirror trong WebView (Tauri) | Vẽ trực tiếp bằng Direct2D/DirectWrite (Win32), AppKit (macOS) |
| Runtime JS | Có (WebView2 / WKWebView) | Không |
| Tiến trình | App + các tiến trình WebView | Một tiến trình |
| Lõi | Các crate Rust `crates/*` | Dùng lại chính các crate đó |

Mọi thứ trên màn hình được vẽ native theo đúng thông số thiết kế của OpenIDEA: thanh tiêu đề 40px,
cột tool window 40px với nút 30px, các "island" bo góc 10px cách nhau 6px, hàng cây 24px, tab 28px
trong dải tab 40px, thanh trạng thái 32px. Bảng màu Islands Light/Dark lấy từ `design/tokens.css`,
và bộ icon là chính các file SVG của bản gốc.

## Trạng thái

Osiris đang chuyển dần từng phần giao diện từ WebView sang native. Bảng dưới đây cho biết phần nào
đã chạy được:

| Phần | Windows (Win32) | macOS (AppKit) |
|---|---|---|
| Cửa sổ tự vẽ khung, kéo thả, Snap Layouts, DPI theo màn hình | ✅ | — |
| Theme Islands Light / Dark | ✅ | — |
| Cây Project (mở rộng lười, tìm nhanh bằng phím, Locate) | ✅ | — |
| Tab editor, đánh dấu file chưa lưu | ✅ | — |
| Editor: gõ, chọn, undo/redo, tự đóng ngoặc, tự thụt lề, comment, nhân bản/xoá/di chuyển dòng, tìm kiếm | ✅ | Chỉ xem file |
| Tô màu cú pháp (tree-sitter của backend, 60+ ngôn ngữ) | ✅ | — |
| Go to File / Search Everywhere (Double Shift) | ✅ | — |
| Chạy file (Python/venv, `odoo-bin -c odoo.conf`, Cargo, Node), tool window Run | ✅ | — |
| Terminal (chạy lệnh từng dòng, chưa phải PTY đầy đủ) | ✅ một phần | — |
| Code completion, LSP, debugger, Git, Database, HTTP client, plugin | ⏳ backend đã có, đang nối vào giao diện native | — |

Phần backend (LSP, DAP, Git, terminal, database, plugin WebAssembly...) nằm trong `crates/` và vẫn
nguyên vẹn. Việc còn lại là nối từng tính năng vào giao diện native.

## Build

Cần Rust (bản stable mới nhất) và, trên Windows, Windows SDK (để nhúng icon và manifest).

```bash
# Windows: exe gọn, 21 bộ ngữ pháp lớn (Rust, TypeScript, C++, C#, F#, OCaml...) nằm trong
# osiris_grammars.dll và chỉ được nạp khi mở file của ngôn ngữ đó. Để DLL cạnh osiris.exe.
cargo build --release -p osiris -p osiris-grammars --features osiris/split-grammars

# Một file duy nhất, mọi bộ ngữ pháp nhúng trong exe (macOS dùng cách này):
cargo build --release -p osiris
```

File chạy: `target/release/osiris.exe` (+ `osiris_grammars.dll`) trên Windows hoặc `target/release/osiris` trên macOS.
Thiếu DLL thì Osiris vẫn chạy, chỉ các ngôn ngữ đó mất tô màu cú pháp, outline và folding.

```bash
osiris.exe                 # mở lại project gần nhất
osiris.exe C:\code\odoo    # mở một thư mục project
osiris.exe main.py         # mở một file
```

## Phím tắt chính (keymap IntelliJ cho Windows)

| Phím | Lệnh |
|---|---|
| Double Shift, Ctrl+Shift+N, Ctrl+E | Tìm và mở file |
| Ctrl+Shift+O / Ctrl+O | Mở project / mở file |
| Alt+1, Alt+4, Alt+F12 | Project, Run, Terminal |
| Shift+F10, Ctrl+F2 | Chạy, dừng |
| Ctrl+F, F3, Shift+F3 | Tìm trong file |
| Ctrl+D, Ctrl+Y, Ctrl+/ | Nhân bản dòng, xoá dòng, comment |
| Ctrl+Shift+↑/↓, Alt+Shift+↑/↓ | Di chuyển dòng |
| Ctrl+W | Mở rộng vùng chọn |
| Alt+F1 | Định vị file đang mở trong cây Project |
| Ctrl+Tab, Alt+←/→ | Chuyển tab |
| Ctrl+S | Lưu tất cả (Osiris cũng tự lưu khi cửa sổ mất focus, như IntelliJ) |

## Cấu trúc mã nguồn

```
app/            Ứng dụng Osiris native
  src/model/    Lõi không phụ thuộc nền tảng: editor, cây project, tô màu, chạy tiến trình
  src/win/      Giao diện Win32 + Direct2D
  src/mac.rs    Giao diện AppKit
  icons/        Bộ icon SVG (expui của IntelliJ và icon riêng)
crates/         Backend Rust: ngôn ngữ, LSP, DAP, Git, terminal, database, plugin...
languages/      Định nghĩa ngôn ngữ (TOML)
java/           Các bridge Java (javac, JUnit, JDBC, Kotlin, JVM inspect)
plugins/, sdk/  SDK và plugin WebAssembly
design/         Tài liệu thiết kế và design token gốc
```

## Giấy phép

Apache License 2.0. Osiris dựa trên OpenIDEA (Apache-2.0) và dùng icon của IntelliJ Platform
(Apache-2.0). Xem [`NOTICE`](NOTICE) và [`THIRD_PARTY_LICENSES.md`](THIRD_PARTY_LICENSES.md).

Osiris không liên kết với, không được JetBrains s.r.o. bảo trợ hay tài trợ. IntelliJ và IntelliJ IDEA
là nhãn hiệu của JetBrains s.r.o.


## SSH trên Windows

Trong **Tools → SSH Configurations…**, bấm **+**, nhập host, cổng và tên người dùng. Chọn Password, Key pair hoặc OpenSSH config and authentication agent. OpenSSH có thể lấy thông tin từ alias trong `~/.ssh/config`.

Bấm **Test Connection**. Với máy mới, kiểm tra fingerprint qua quản trị viên hoặc một kênh tin cậy trước khi chọn **Trust and Retry**. Bấm **Apply** để lưu cấu hình chung. Mật khẩu và passphrase nằm ngoài `settings.toml`. Bỏ chọn **Save password** để chỉ giữ mật khẩu trong phiên Osiris hiện tại.

- **Terminal → ⌄ → SSH Session…** hoặc **Tools → Start SSH Session…** mở shell của máy đã chọn.
- **Tools → Browse SSH Host…** mở Remote Host. Chọn máy để duyệt SFTP. Nhấp đúp thư mục để vào, bấm đường dẫn để nhập vị trí khác. Chuột phải để mở shell tại thư mục, tạo thư mục, tải file, đổi tên, xóa hoặc sao chép đường dẫn.
- **Open** tải bản làm việc về thư mục tạm. **Ctrl+S** lưu cục bộ. Để ghi lên máy chủ, nhấp phải trong editor, chọn **Upload to SSH Host…**, kiểm tra đích và xác nhận. Osiris kiểm tra nội dung từ xa trước khi ghi. Nếu có thay đổi, giữ bản cục bộ và mở lại file trên server để đối chiếu. Việc ghi qua SFTP không có khóa độc quyền.
- File trên 16 MiB dùng **Download to…**. **Upload Files…** dùng để thêm file mới. Thao tác xóa thư mục trên server bao gồm nội dung bên trong và không qua Recycle Bin.
