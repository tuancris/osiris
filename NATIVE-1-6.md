# Osiris Win32 — đợt triển khai 1–6

Dùng cùng [bảng đối chiếu OpenIDEA](UI-AUDIT-2026-12-14.md). Các mục dưới đây chỉ phản ánh phần đã nối vào Win32. Chưa thể đánh dấu hoàn thành đợt nào theo tiêu chí tương đương toàn bộ OpenIDEA.

| Nhóm | Cách dùng bản mới | Giới hạn và phần cần làm tiếp |
|---|---|---|
| 1 · Editor | Chuột phải tab → Split Right hoặc Split Down. Khi mở ít nhất hai file, mỗi bên có hàng tab riêng. Kéo một tab đã lưu ra ngoài cửa sổ để mở trong tiến trình khác. | Có thể tiếp tục chia nhóm chứa ít nhất hai file. Mỗi lần chia theo tỷ lệ 50/50. Chưa kéo được vách ngăn hoặc tách file chưa lưu. Cửa sổ tách không đồng bộ bộ đệm với cửa sổ cũ. |
| 1 · Project | Chuột phải trong cây Project → File Nesting. Mặc định tắt như OpenIDEA. Nhấp mũi tên cạnh file cha để xem file con. | Ba quy tắc Go, TSX, CSS theo fileNesting.ts. Cần thêm giao diện sửa quy tắc. |
| 1 · Search Everywhere | Double Shift → Classes hoặc Symbols. Quét file chưa mở trên luồng nền, hủy khi đóng popup. | Gộp kết quả workspace/symbol từ language server đang chạy với khai báo tìm bằng bộ quét file. Độ phủ ngữ nghĩa phụ thuộc server. Tối đa 30.000 dòng đang mở, 50.000 khai báo từ đĩa, mỗi file trên đĩa tối đa 2 MiB, hiển thị 500 kết quả. Chưa có Text và tùy chọn phạm vi. |
| 2 · Run | Mở lệnh chạy thứ hai khi lệnh đầu còn hoạt động. Chọn tab để đưa phiên đó lên đầu và dùng nút Stop trong Run. | Stop chung có thể dừng mọi tiến trình. Ba log cũ chỉ để đọc. Phiên nền đã kết thúc được bỏ khỏi danh sách khi chạy lệnh mới. |
| 2 · Debug | Khi dừng ở breakpoint, bấm Threads để đổi ngăn xếp, khung thực thi và biến. | Có thể chạy đồng thời và chuyển giữa nhiều phiên Debug. Danh sách phụ thuộc adapter. Chưa có giao diện tạm dừng riêng từng thread. |
| 2 · Terminal | Ctrl+F để tìm trong bộ đệm, Enter hoặc Shift+Enter để chuyển dòng, Esc để thoát. Màu chữ ANSI 16 màu, 256 màu và RGB. | Tìm đúng hoa thường, đánh dấu cả dòng. Chưa có đầy đủ kiểu chữ và màu nền ANSI. |
| 3 · Git | Chuột phải editor → Resolve Conflicts… → chọn Yours, Theirs hoặc Both cho từng khối → Apply. Xem lại trong editor trước khi lưu. Local History giữ mốc sau khi đóng và mở lại tab. | Hỗ trợ marker Git chuẩn và diff3. Chưa tự stage hoặc xử lý xung đột nhị phân. Lịch sử giữ trong RAM tối đa 8 mốc/file tới 512 KiB, 64 tab đã đóng và 8 MiB tổng dung lượng logic của các tab đó. Mỗi file có thêm tối đa 8 bản trên đĩa tại %LOCALAPPDATA%/Osiris/LocalHistory. Bỏ qua tên bắt đầu bằng .env, id_ hoặc kết thúc bằng .pem, .key. Nội dung lưu dạng văn bản. |
| 4 · Settings | Keymap → nhấp đúp lệnh để gán thêm phím, Delete để xóa phím thêm. Python Interpreter → Create .venv → Apply. Project Structure → Browse để chọn java.exe, node.exe, go.exe và cargo.exe. | Hỗ trợ F1–F12 và tổ hợp Ctrl/Alt với chữ, số, có thể thêm Shift. Giữ phím mặc định. Run File và Run Configurations dùng SDK project cho tên lệnh chuẩn. Đường dẫn chỉ định riêng có ưu tiên cao hơn. Debug và LSP nhận PATH theo project. Server đã chạy cần khởi động lại để nhận môi trường mới. |
| 5 · Database | Mở bảng → nhấp đúp ô → Apply edit. Chuột phải schema → Show Diagram hoặc Compare Schema with. | Chỉ sửa cột ngoài khóa chính trong bảng ghi được, dùng khóa chính và giá trị cũ để kiểm tra. Thêm bằng JSON có hỗ trợ null, xóa bằng xác nhận DELETE. Chưa có nút riêng đặt NULL cho ô đang sửa. Sơ đồ tập trung vào bảng đang chọn. So sánh cột, chỉ mục và khóa ngoại trong cùng nguồn, chưa sinh migration. |
| 6 · Agent | New Agent Task → + → Compare Models, Send as Swarm, Automations, Auto Memory hoặc Skill policies. Settings → MCP Servers → MCP Registry → Search để điền mẫu rồi tự kiểm tra trước khi lưu. | Compare khởi chạy hai tác vụ trong hai Git worktree, xem riêng trong danh sách. Swarm Board hiển thị các nhóm. Hẹn một lần hoặc lặp mỗi 5, 15, 30, 60 hay 120 phút trong khi project còn mở. Lịch không lưu qua lần thoát IDE. Registry chỉ lấy trang đầu. Chính sách phụ thuộc CLI. |

## Xác minh ngày 15/12/2026

Bản Windows đã cài khớp SHA-256 63EFCDECC1CA6E5B42811D9A8A8FB42988B6143C082E890A7785721AF73AC53B. Cargo báo 77 cảnh báo ứng dụng. Hai shortcut Desktop và Start Menu cùng dùng file này.

- Trước thay đổi SDK, 166 bài mặc định và 25 bài tích hợp đã đạt sau nhiều lượt. Gemini được chạy riêng.
- Sau thay đổi SDK, 167 bài mặc định và 7 bài tích hợp đạt. Gồm Run đa ngôn ngữ, Debug đa ngôn ngữ, debugpy, điều hướng Python và ba máy chủ dữ liệu cục bộ. Các bài khác chưa chạy lại trên mã cuối.
- Bật OSIRIS_TEST_DB_WRITES=1 chỉ trên máy chủ thử dùng một lần. Đã kiểm tra INSERT có NULL, UPDATE có dấu nháy, từ chối UPDATE và DELETE từ dữ liệu cũ, xóa đúng bản ghi và đọc lại trên PostgreSQL, MariaDB và MySQL. Các preset khác trỏ chung máy chủ không đại diện cho kiểm thử riêng từng hệ.
- app/tools/hidden_tests.py đối chiếu tên desktop trước khi chạy. Không thao tác trên cửa sổ đang làm việc. Chưa so ảnh từng pixel hoặc đo thời gian mở bản này.

## Mã tham chiếu

- [Quy tắc File Nesting](../github/openidea/src/features/project-tree/fileNesting.ts)
- [Search Everywhere](../github/openidea/src/features/search/everywhere/SearchEverywhere.tsx)
- [Local History](../github/openidea/src/features/vcs/LocalHistory.tsx)
- [Biểu đồ kết quả](../github/openidea/src/features/database/ChartView.tsx)
- [Mức sử dụng context](../github/openidea/src/features/agents/session/ContextMeter.tsx)

## Xác minh bản mở rộng ngày 14/12/2026

Bản cài Windows có SHA-256 `0362FEA6AC23637AA42623C462B25A9D4E8C568C00BAA85BE54BDF9FFDA793E4`, khớp với cargo build --release -p osiris. Build còn 77 cảnh báo.

- 165 bài mặc định đạt khi chạy tuần tự, 25 bài đánh dấu ignored. Đã chạy thêm 8 bài trong số đó. Tổng cộng 173 bài riêng biệt đạt và 17 bài chưa chạy lại.
- Python debugpy đã chuyển từ thread chính sang hàm worker rồi trở về, tiếp tục tới khi kết thúc. Đã chạy lại 4 lần. Khi thread chỉ ngủ trong thư viện chuẩn, debugpy với justMyCode có thể trả về danh sách khung rỗng. Kiểm thử bổ sung dùng hàm worker trong mã người dùng.
- Win32 thử giao diện sáng và tối, hai tiến trình Python song song, tìm class chưa mở và mở lại file sau khi đóng tab. Đã kiểm tra tạo .venv và từ chối ghi đè thư mục có sẵn.
- SQLite thử cập nhật giá trị chứa dấu nháy đơn, từ chối sửa khóa chính, phát hiện thao tác ghi dựa trên dữ liệu cũ và đọc lại kết quả. Chưa kiểm thử ghi trên hệ quản trị khác.
- Agent dùng ACP cục bộ để thử hai lượt hỏi đáp, hai Git worktree, hủy lịch, kích hoạt lịch với thời gian chờ bằng 0 và tạo phiên điều phối Swarm. Chưa kiểm chứng giao việc giữa nhiều model thật. MCP Registry trả về kết quả trực tuyến. Đã thử MCP stdio, cửa sổ Agent, Python Console/pytest và plugin Marketplace.
- Bản cài đã thử [Classes](target/six-symbol.png), [hai nhóm tab](target/six-split.png), kéo tab đã lưu sang cửa sổ riêng và [Merge](target/six-merge.png). Sau Accept Theirs → Apply và đóng project thử, file trên đĩa chỉ còn dòng value = 42.
- Thời gian từ khởi tạo tiến trình đến khi cửa sổ visible trên project nhỏ là 10.437 ms ở lần đầu sau khi thay file và 49–72 ms khi mở lại. Working Set khoảng 35 MiB sau 1 giây. Chưa xác định nguyên nhân lần đầu chậm. Không dùng kết quả này để suy ra hiệu năng khi mở project Odoo lớn.

## Lần kiểm tra trước khi mở rộng

- Kiểm tra mã Windows bằng rustc với phụ thuộc release, chạy bản test tối ưu mức 1 trong thư mục app theo thứ tự. 163 bài mặc định đạt. Có thêm 7 bài đạt gồm cửa sổ Agent, ACP local-test, MCP stdio, debugpy, pytest và console Python, basedpyright và plugin Marketplace có chữ ký. Chưa chạy lại 16 bài tích hợp khác. Bản release tạo bởi cargo build --release -p osiris có 77 cảnh báo.
- Bài workbench_interactions dùng cửa sổ Win32 ẩn với hai theme. Đã thử Split Right, Split Down, chuyển vùng sửa, đổi thứ tự tab, tìm lệnh, tìm class và chọn symbol tới dòng 2.
- Ảnh thật từ file cài đặt trên project tạm gồm [Search Everywhere](target/upgrade.png), [Classes](target/classes.png) và [Split Right](target/split.png). Ảnh nằm trong target nên có thể mất khi dọn build.
- Phép đo dùng cùng project có một file demo.txt, cửa sổ 1200 × 780 ngoài vùng màn hình, theme tối, thư mục APPDATA tạm. Tính từ trước khi tạo process tới lúc cửa sổ đúng PID có trạng thái visible, lấy Working Set sau đó 1 giây. Không đo thời điểm hoàn tất index. Lần đầu sau thay file mất 9.147 ms, hai lần kế tiếp mất 51 và 56 ms. Chưa xác định nguyên nhân chậm lần đầu.
- Khi đã ngừng biên dịch, ba lần đo lại bản sao lưu mất 69, 57, 59 ms và dùng 62,2 / 54,3 / 54,1 MiB. Ba lần với bản mới mất 53, 51, 52 ms và dùng 34,7 / 34,8 / 34,9 MiB. Chưa thể quy khác biệt RAM cho một thay đổi cụ thể. Chưa so cùng tải với OpenIDEA.
- Chưa thử thực tế từng thao tác của Keymap, Chart, Skills, Memory, Changes hay mọi runtime. Chưa đối chiếu toàn bộ giao diện với OpenIDEA ở cùng DPI.
