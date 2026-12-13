# Đối chiếu Osiris Win32 với OpenIDEA

Mốc kiểm tra 13/12/2026. Phạm vi là giao diện Windows trong app/src/win. Số cửa sổ không đại diện cho phần trăm hoàn thành IDE. OpenIDEA có 57 thư mục trong src/features, có tính năng đăng ký nhiều cửa sổ, có tính năng không có cửa sổ riêng.

## Cửa sổ công cụ

Đối chiếu Tool::ALL trong tools.rs với các nhánh vẽ riêng trong paint.rs và hàm create trong panels/*.rs. Trong 35 mục của Osiris, 21 có giao diện riêng, 14 còn thiếu panel. Một vài thao tác tương ứng vẫn có thể dùng qua menu hoặc editor.

| Nhóm | Đã có giao diện | Chưa nối panel |
| --- | --- | --- |
| Workbench | Project, Notifications | |
| Chạy và kiểm tra | Run, Debug, Terminal, Problems, Unit Tests | Build, Services, Coverage, Profiler |
| Database | Database, Database Output | |
| Điều hướng | Find, Find Usages, TODO, Bookmarks, Structure, Hierarchy, Documentation, Duplicates, Inspection Results | |
| Python | Python Console, Python Packages | Plots, Jupyter Variables |
| VCS và tích hợp | Git | Commit, Pull Requests, GitHub Issues, GitHub Actions, Remote Host, GraphQL, Logcat, NuGet |

Các đăng ký registerToolWindow trong src/features của bản gốc còn có Agents, Endpoints, Maven, Gradle, sbt, Flutter Property Editor, Flutter Widget Preview, Ports và Compare. Các mục này chưa có mục riêng trong Tool::ALL. Một số mục chỉ xuất hiện theo dự án hoặc plugin.

## Điều hướng và Python trên Win32

- Ctrl+Shift+F mở Find in Files. Enter bắt đầu tìm. Có phân biệt hoa thường, nguyên từ, regex, mặt nạ tên tệp và tìm trong thư mục từ cây Project. Hiển thị một hàng mỗi dòng khớp. Chưa có preview chia đôi, nhiều tab kết quả hoặc Replace in Files.
- TODO quét TODO/FIXME. F11 đánh dấu dòng, Alt+2 mở Bookmarks. Lưu trong state.ini theo đường dẫn project. Vị trí bookmark chưa tự dời khi chèn dòng.
- Alt+7 mở Structure. Alt+F7 tìm các nơi tham chiếu. Documentation lấy hover. Hierarchy hiện các hàm gọi đến, chưa có hướng ngược lại và phân cấp kiểu. Cần language server của ngôn ngữ tương ứng. Dùng Refresh để tải lại.
- Inspection Results hiển thị chẩn đoán LSP đã nhận. Chưa có bộ kiểm tra toàn project. Duplicates dùng ide-analysis trên project, chưa có giao diện chỉnh ngưỡng và so sánh hai đoạn cạnh nhau.
- Python Console dùng interpreter của project, giữ phiên, hỗ trợ lịch sử phím lên/xuống, xem biến và nhập liệu. Giao diện Rust gọi một script Python nhúng khi mở console. Python Packages liệt kê và lọc package đã cài. Chưa có cài đặt hoặc nâng cấp. Unit Tests chạy pytest theo project và hiện log, chưa có cây test, cần cài pytest trong interpreter đã chọn.

## Run/Debug Configurations

Mốc đối chiếu là src/features/run/ConfigForm.tsx, runTemplates.ts, crates/ide-remote và crates/ide-run.

| Phần | Osiris Win32 | Còn thiếu hoặc cần thử thêm |
| --- | --- | --- |
| Modify options | Alt+M, chuyển stdin từ file, nạp nhiều file .env phân cách bằng dấu chấm phẩy, ghi nối log, ẩn cửa sổ Run khi khởi chạy | PTY, chạy song song nhiều phiên cùng cấu hình, watch, Before launch, build policy và hành vi focus |
| Run on | Local, Docker image, Compose service, WSL distro theo cấu hình | SSH, danh mục target dùng chung, mapping và tùy chọn nâng cao. Cần chạy thực tế trên Docker, Compose và WSL |
| Templates | Mẫu từng loại tiến trình theo project trong .osiris/runTemplates.json. Áp dụng khi tạo cấu hình mới | Chưa hỗ trợ mẫu Compound. Đối chiếu thêm hành vi reset và lưu toàn cục |
| Debug adapter | Python debugpy, chọn interpreter riêng cho adapter, script/module, env, debug thư viện | Các adapter ngôn ngữ khác, remote và debug nhiều tiến trình |
| Compound | Lồng nhóm, loại trùng, kiểm tra vòng, dừng nhóm | Debug nhóm và quản lý từng phiên |

## Database

Mốc đối chiếu là src/features/database/DatabaseView.tsx, SourceDialog.tsx, vendors.ts và WorkspaceEditor.tsx. Panel dùng lại DbManager trong crates/ide-db. Runtime chỉ tạo khi truy cập Database.

- Menu có 22 mẫu. Hộp thoại Win32 gồm General, Options, SSH/SSL, Schemas và Advanced. PostgreSQL hỗ trợ đặt tên tự động, nhập URL hoặc nhập từng trường, thử kết nối trước khi lưu và mở lại nguồn đã lưu. SQLite cần chọn tệp có sẵn. Mật khẩu đi qua API set_password của backend.
- Nhấp nguồn để tải schema, nhấp schema để tải bảng. Nhấp đúp bảng để xem dữ liệu. Chuột phải trên nguồn để di chuyển vào thư mục hoặc gỡ khỏi dự án.
- Query Workspace dùng dialog, chạy SQL bằng Ctrl+Enter. Kết quả giới hạn 500 dòng. Cuộn ngang bằng Shift và con lăn.
- Duyệt bảng có First, Previous, Next, mỗi trang tối đa 500 dòng. Database Output giữ kết quả gần nhất và tối đa 100 thông báo trong RAM, xóa khi đổi project. Nếu dữ liệu thay đổi giữa hai lần truy vấn, thứ tự có thể thay đổi.
- Cần bổ sung chỉnh sửa ô, nhiều console lưu phiên, lịch sử và quản lý giao dịch trong console. SSH/SSL có form cấu hình, JDBC mới có thêm và chọn profile. Chưa có đầy đủ quản lý driver, external TCP tunnel hay bộ chọn schema theo từng database như bản gốc. Đã thử PostgreSQL 16 cục bộ và SQLite.

## Kiểm thử

Chạy cargo test --locked -p osiris. Để chạy cả ba bài tích hợp Python, đặt OSIRIS_TEST_PYTHON tới python.exe có debugpy và pytest, thêm thư mục chứa basedpyright-langserver vào PATH và chạy cargo test --locked -p osiris -- --include-ignored --skip postgres_live_connection. Để chạy thêm postgres_live_connection, dùng cụm PostgreSQL thử nghiệm tại 127.0.0.1, database postgres, tài khoản formtest có mật khẩu SCRAM. Đặt OSIRIS_TEST_PG_PORT và OSIRIS_TEST_PG_PASSWORD trong môi trường kiểm thử rồi bỏ --skip postgres_live_connection. Các bài kiểm thử sử dụng thư mục tạm. Bài SQLite tạo tệp riêng, kiểm tra kết nối, lưu, schema, bảng, DDL, truy vấn và ngắt kết nối. Bài debugpy chạy module Python và tiếp tục từ điểm dừng. Các bài kiểm thử logic không xác nhận bố cục bằng ảnh hay mức RAM khi dùng project thực tế.


### Data Source — kiểm tra theo loại kết nối

- Đối chiếu với `src/features/database/SourceDialog.tsx` và `vendors.ts` trong repo gốc. Chạy `cargo test --locked -p osiris database::form` để kiểm tra tạo và mở lại cấu hình của 22 mẫu, URL, tab, DuckDB và Snowflake. Đây là kiểm tra mô hình dữ liệu, không mở 22 máy chủ.
- SQLite có General, Options và Advanced. JDBC, DuckDB và Snowflake có thêm Schemas. Các loại còn lại có cả SSH/SSL.
- DuckDB cần hồ sơ JDBC đã cài. Có thể nhập đường dẫn, chọn tệp, mở in-memory, khai báo DuckLake hiện có hoặc nhập URL. Chưa có quy trình tạo catalog DuckLake mới.
- Chưa đối chiếu đầy đủ quản lý driver JDBC, gợi ý thuộc tính, mẫu chọn schema trên server và cấu hình tunnel ngoài.
