# Osiris — kiểm tra độc lập nhóm 1–10 (Claude, 15/12/2026)

Mục tiêu: xác minh các mục NATIVE-1-6.md và NATIVE-7-10.md, tìm lỗi thật và sửa. Bản sao lưu trước khi sửa: `git stash list` → `pre-claude-audit-2026-12-15` (không đụng vào working tree).

## Kết luận

**Chưa hoàn thiện tuyệt đối.** Các luồng chính của 10 nhóm đều có, nhưng độ sâu còn xa OpenIDEA:

| Mảng | OpenIDEA (dòng TS, không tính test) | Osiris (dòng Rust) |
|---|---:|---:|
| Toàn bộ giao diện | ~575.000 | ~46.000 |
| VCS / Git | 77.526 | ~4.300 |
| Agents | 47.959 | ~4.800 |
| Run | 39.751 | (run.rs, runconfigs, runchooser) |
| Settings | 32.291 | ~1.800 |
| Database | 32.050 | ~2.500 |

Số dòng không đo chính xác mức tương đương. Nó chỉ cho thấy còn nhiều màn hình và tùy chọn chưa có.

## Lỗi tìm thấy và đã sửa

Rà soát đọc mã chia theo 5 mảng, mỗi phát hiện được đối chiếu với mã xung quanh. Bộ test cũ (172 bài) không bắt được lỗi nào trong số này.

**Treo / mất dữ liệu**
- Close All Tabs lặp vô hạn trên luồng UI khi một file không lưu được → `actions.rs`.
- Close Other Tabs chọn sai tab sau khi một tab không đóng được.
- Close Project bỏ chỉnh sửa chưa lưu khi lưu thất bại. Nó cũng không dừng agent, lịch Automations, phiên Run và Debug → `mod.rs` CLOSE_PROJECT.
- Phiên Debug nền không bao giờ dừng khi thoát IDE hoặc đổi project → `ide.rs stop_debug_sessions`.

**Run / Debug**
- Stop chỉ giết tiến trình con trực tiếp (`cmd.exe` của `mvnw.cmd`, `gradlew.bat`, `npm.cmd`, `cargo run`). Chương trình thật vẫn chạy, phiên kẹt ở trạng thái "Running". Mỗi lần chạy giờ có một Job Object → `model/run.rs`, có test `stop_ends_the_whole_process_tree`.
- Nút Stop trên một dòng cấu hình trong chooser dừng mọi phiên và cả debugger. Giờ chỉ dừng cấu hình đó.
- Rerun chạy thêm bản thứ hai bên cạnh bản cũ, gây xung đột cổng. Giờ dừng rồi khởi động lại.
- Chooser không thấy phiên chạy nền.
- Đường dẫn SDK có dấu ngoặc kép, hoặc trỏ tới SDK đã gỡ, làm hỏng mọi Run và Debug. JAVA_HOME bị đặt sai cho shim `javapath`.
- Bridge Debug Java chạy bằng JDK của project, nên lỗi nếu JDK dưới 17. Giờ chỉ dùng JDK project khi từ 17 trở lên.

**Editor / Search / History**
- Tab mới (file, trang Agent) có thể rơi vào nhóm split không hiển thị: không có tab và bị vẽ đè lên mọi khung → `App::tab_group`.
- Search Everywhere đổi dòng đang chọn khi kết quả nền về, nên Enter mở nhầm file.
- Local History ẩn bản lưu trên đĩa khi RAM đã có 8 bản.
- Kéo tab ra cửa sổ mới mở nhầm project. Giờ truyền project.

**Database**
- Delete row và kiểm tra giá trị cũ khi sửa ô dùng `=` trên cột json, xml, hình học, float, nên luôn lỗi hoặc không khớp. Giờ bỏ qua các cột đó.
- Insert JSON gửi boolean dạng `'true'`, và làm tròn âm thầm số lớn hơn 2^53.
- Ô NULL không chỉnh sửa bị ghi thành `''`.
- Compare Schema hiển thị đảo hai bên.
- Nút + Row và Delete row vẫn bật với nguồn chỉ đọc.
- Tạo `.venv` thất bại để lại thư mục chặn mọi lần thử sau.

**Agent / MCP**
- Nút Test MCP không chạy được với HTTP/SSE. Giờ kiểm tra qua curl.exe, header đi qua file tạm.
- Registry không điền biến môi trường bắt buộc và lưu nguyên placeholder `{TOKEN}`. Còn có thể crash nếu bấm vào kết quả cũ.
- Một lần đọc Credential Manager thất bại có thể xóa vĩnh viễn token MCP.
- Drop Runtime tokio từ chính task của nó gây panic khi đổi project.
- Automations lặp chạy chồng khi lượt trước chưa xong, sinh thêm CLI và worktree.
- Đăng nhập ẩn bỏ mất URL đăng nhập. Codex API key không có timeout.
- Menu "+" quét đĩa tìm skills trên luồng UI.

**Terminal / phím tắt / khác**
- Bảng màu ANSI không đọc được trên theme sáng.
- Dòng tìm thấy bị lệch sau khi bộ đệm cuộn bỏ dòng cũ. Khi đang tìm, gõ phím không về shell được.
- Phím tắt tự gán cướp phím của Terminal và ô tìm kiếm. Tổ hợp built-in chưa nằm trong danh sách xung đột.
- Remote Host: không có nút Parent ở thư mục rỗng, `~` không mở rộng, symlink tới thư mục hiện là file.
- Endpoints nhận nhầm `@widget(` thành GET và sắp xếp số dòng như chuỗi. Flame Graph bỏ mẫu hợp lệ khi gần giới hạn nút.
- Docker không thao tác được container có nhiều tên.
- Unit Tests không mở được file khi rootdir của pytest khác project.
- Dependency Analyzer chạy script build mà không hỏi.
- Con trỏ nhấp nháy vẽ lại toàn bộ cửa sổ 2 lần/giây kể cả khi Osiris không được focus hoặc bị thu nhỏ.

## Hiệu năng

- `osiris.exe` release nặng 145 MB (55 MB mã, 81 MB dữ liệu tĩnh), do kèm grammar tree-sitter, runtime WASM của plugin và driver nhiều loại database.
- Mở lần đầu một bản sao mới của exe mất 1.267 ms chỉ riêng việc Defender quét. Lần sau chỉ 2 ms, và exe nhỏ mất 90 ms. Đây có thể là nguyên nhân chính của 9–10 s ở lần chạy đầu sau mỗi lần cập nhật.
- Đề xuất: tách Database, plugin WASM và Agent sang tiến trình hoặc DLL trợ giúp nạp khi cần, và ký số bản phát hành.

## Kiểm thử

- Mặc định: 172/172 trên mã gốc, 173/173 sau khi sửa (cộng test JDK bridge). Test hồi quy mới cho Stop theo cây tiến trình và cho Database được chạy ở lượt build cuối.
- Tích hợp chạy lại trên mã đã sửa: create_project_environment, python_console_packages_and_pytest, python_navigation, debugpy_module_breakpoint, mcp_stdio_cycle, agent_e2e, agents_window_flow, polyglot_live, e2e_java_application_build_run_debug và remote_cli_fixtures đều đạt. `java_breakpoint` cần `OSIRIS_DAP_FIXTURES`, chưa dựng.
- Mọi bài chạy trên desktop Windows ẩn (`app/tools/hidden_tests.py`), ưu tiên CPU Idle.

## Đợt 2 (15/12, chiều)

- Bản release chứa các sửa lỗi trên đã được cài (trước đó chỉ build, chưa cài).
- Local History ghi đĩa trên luồng nền, không chặn UI khi mất focus.
- Thanh tìm kiếm Terminal nổi trên nội dung, không đổi kích thước ConPTY khi mở hoặc đóng.
- Database có nút Set NULL khi sửa ô (có test).
- Phím tắt tự gán bỏ qua AltGr (Ctrl+Alt từ phím Alt phải), không cướp ký tự của bàn phím Đức, Ba Lan…

## Còn mở

- Tên gói npm của Grok là `@xai-official/grok`, chưa có trang chính thức của xAI xác nhận.
- Diagram chưa cuộn được cột. Keymap chỉ cho một phím phụ mỗi lệnh.
- Phần lớn khác biệt về độ sâu so với OpenIDEA (bảng trên).
