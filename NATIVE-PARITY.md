# Đối chiếu Osiris Win32 với OpenIDEA

Mốc kiểm tra 13/12/2026. Phạm vi là giao diện Windows trong app/src/win. Số cửa sổ không đại diện cho phần trăm hoàn thành IDE. OpenIDEA có 57 thư mục trong src/features, có tính năng đăng ký nhiều cửa sổ, có tính năng không có cửa sổ riêng.

## Cửa sổ công cụ

Cả 35 mục trong Tool::ALL đều có giao diện Win32. Project, Run, Debug và Problems có nhánh vẽ riêng. 31 mục khác sử dụng Panel. Bài kiểm thử registry kiểm tra việc tạo panel, không đo độ tương đồng giao diện.

| Nhóm | Cửa sổ |
| --- | --- |
| Workbench | Project, Notifications |
| Chạy và kiểm tra | Run, Debug, Terminal, Problems, Unit Tests, Build, Services, Coverage, Profiler |
| Database | Database, Database Output |
| Điều hướng | Find, Find Usages, TODO, Bookmarks, Structure, Hierarchy, Documentation, Duplicates, Inspection Results |
| Python | Python Console, Python Packages, Plots, Jupyter Variables |
| VCS và tích hợp | Git, Commit, Pull Requests, GitHub Issues, GitHub Actions, Remote Host, GraphQL, Logcat, NuGet |

### Phạm vi 13 panel mới

Mở từ menu hoặc dấu … trên thanh bên. Bấm nút trong panel để chạy. Lệnh dùng thư mục project và công cụ trên PATH. Chỉ chạy mã và kết nối kernel mà bạn tin cậy. Khi đổi project, Osiris dừng các phiên của 13 panel và xóa kết quả khỏi giao diện.

| Công cụ | Đã nối | Còn thiếu so với bản gốc |
| --- | --- | --- |
| Build | Nhận dạng project, nhập lệnh trực tiếp, xem log và dừng | Cây lỗi và nhảy tới vị trí lỗi |
| Services | Trạng thái Run và danh sách Docker qua docker ps | Quản lý container, thống kê |
| Coverage | Chạy file Python với coverage.py và xem bảng theo file, nhấp đúp mở file | Nhiều bộ kết quả, tô dòng trong editor |
| Profiler | Bảng hàm cProfile theo tổng thời gian | Flame graph và cây lời gọi |
| Plots | Chạy script riêng với matplotlib Agg, xem tối đa 8 hình đang mở khi kết thúc | Tự nhận hình từ Run, Debug, Console và phóng to |
| Jupyter Variables | Đọc biến kernel Python cục bộ đang chạy bằng jupyter_client, nhập đường dẫn JSON | Tự nhận kernel của notebook đang chọn |
| Pull Requests, GitHub Issues, GitHub Actions | gh CLI đã đăng nhập, lấy tối đa 100 mục của repo, tìm hoặc lọc, nhấp đúp sao chép ô | Review, thay đổi trạng thái và job logs |
| Remote Host | Liệt kê một thư mục máy POSIX qua OpenSSH dùng khóa hoặc agent | Cây SFTP, FTP, tải tệp lên và xuống |
| GraphQL | POST truy vấn qua curl, Ctrl+Enter để gửi, xem JSON | Schema, biến và quản lý xác thực |
| Logcat | adb, serial tùy chọn, lọc tag và mức log, Start và Stop | Chọn thiết bị từ danh sách, lọc theo tiến trình |
| NuGet | dotnet list package và dotnet package search | Cài đặt, cập nhật và gỡ |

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

## Kiểm tra luồng native ngày 13/12/2026

- Run widget theo ConfigChooser.tsx. Chọn cấu hình trên thanh tiêu đề, tìm kiếm, ghim, Recent, Edit và Delete. Alt+Shift+F10/F9 mở danh sách Run/Debug. Shift+F10/F9 dùng cấu hình đã chọn.
- Commit (Ctrl+K) hiển thị thay đổi và cho chọn từng tệp. Nhấp đúp để xem Diff. Commit dùng toàn bộ nội dung đã lưu của tệp được chọn, kể cả khi chỉ một phần tệp đã stage. Chưa có chọn từng hunk, stash hay kiểm tra trước commit như bản tham chiếu.
- Git (Alt+9) hiển thị tối đa 300 commit, lọc nhánh cục bộ và xem tệp trong commit. Diff hỗ trợ hai cột, unified và bỏ qua khoảng trắng. Chưa hỗ trợ sửa trực tiếp trong Diff, đồ thị merge hay diff nhị phân.
- Terminal (Alt+F12) dùng ide-terminal và bộ phân tích vte, tạo phiên khi mở. Có nhiều tab và cuộn lịch sử. Chưa hỗ trợ đầy đủ màu ANSI, alternate screen và chọn văn bản bằng chuột.
- Editor hỗ trợ Alt+J, Alt+Shift+J, Ctrl+Alt+Shift+J, Alt+Shift+click, Ctrl +/- và Ctrl+Shift +/-. Gấp khối dựa trên thụt lề hoặc dấu ngoặc. Chưa có đầy đủ hành vi của CodeMirror.

## Kiểm thử Windows mở rộng ngày 13/12/2026

`native_tool_frames` tạo cửa sổ Win32 ẩn và vẽ từng công cụ bằng Direct2D ở 900×640 và 1440×900, sáng và tối. Bài này kiểm tra tiêu đề trong khung và tọa độ hữu hạn. Nó không bấm tất cả nút, không gọi `opened` và không so sánh ảnh từng pixel.

| Công cụ | Đã kiểm tra ngoài bước vẽ | Phạm vi còn thiếu |
| --- | --- | --- |
| Project, Find, TODO, Duplicates | Thứ tự tệp, tìm và thay, dò comment, phân tích cả nội dung chưa lưu | Dự án rất lớn, ổ mạng |
| Structure, Documentation, Hierarchy, Find Usages | basedpyright trả symbol, hover, hàm gọi và tham chiếu | Language server ngoài Python |
| Bookmarks, Notifications, Problems, Inspection Results | Vẽ khung | Cần kiểm thử tương tác và lưu trạng thái |
| Run, Debug | Runner chạy Java, JS, PHP, Python, Go, Rust, npm. debugpy dừng breakpoint | Debug ngoài Python, không đảm bảo mọi framework |
| Terminal, Commit, Git | Shell giữ trạng thái, Git thật bảo toàn staging tệp khác | Terminal toàn màn hình, Git remote |
| Build | Lệnh Cargo, đọc vị trí Rust, Java, C# | Chưa hỗ trợ mọi định dạng compiler, chưa so pixel |
| Database, Database Output | SQLite, PostgreSQL 16, MariaDB 11.4, DuckDB, H2. Mẫu MySQL chạy trên MariaDB | Chưa thử máy chủ MySQL riêng hoặc toàn bộ 22 đích |
| Python Console, Python Packages, Unit Tests | Python, danh sách package, pytest | Các môi trường conda, nhiều interpreter |
| Coverage, Plots, Profiler, Jupyter Variables | Script thử và kernel cục bộ | Cần kiểm tra tương tác trên dữ liệu lớn |
| GraphQL, NuGet | HTTP loopback và lệnh .NET SDK tìm package, liệt kê package | Auth và nguồn riêng |
| Pull Requests, GitHub Issues, GitHub Actions, Services | Lệnh và JSON mẫu | Tài khoản gh và Docker Engine thật |
| Remote Host, Logcat | Tham số SSH và adb | Chưa thử máy SSH, thiết bị Android |

Chạy `cargo test --locked -p osiris` để kiểm tra cơ bản. Bài `polyglot_live` cần JDK 11+, PHP, Python, Node, npm, Go và Cargo trong PATH của tiến trình test. Bài `maria_live_connection` dùng MariaDB thử riêng ở 127.0.0.1 với database probe và user formtest, biến OSIRIS_TEST_MARIA_PORT và OSIRIS_TEST_MARIA_PASSWORD. Chỉ chạy `--include-ignored` khi các môi trường thử đã sẵn sàng.

DuckLake cần driver hỗ trợ AUTOMATIC_MIGRATION false. JDBC 1.4.2.0 không nhận tùy chọn này. Đã kiểm tra thành công tạo catalog mới, từ chối tạo đè và mở lại chỉ đọc với JDBC 1.5.6.0 và JDK 21. Đặt DUCKDB_JDBC_JAR rồi chạy `cargo test -p ide-db --locked --test integration jdbc::duck -- --ignored`. Kết quả này áp dụng cho backend.

Kiểm tra bổ sung trong native_tool_frames dùng một project Rust tạm có lỗi kiểu dữ liệu ở dòng 2. Bài test chạy Cargo qua panel Build, đợi mục lỗi xuất hiện, gọi xử lý nhấp đúp và xác nhận editor mở đúng tệp, đúng dòng. Với Notifications, bài test tạo thông báo, mở panel để đánh dấu đã đọc và xóa lịch sử. Còn thiếu thử từng hành động trong thông báo.

Trong 28 bài backend bị bỏ qua theo mặc định, đã chạy riêng 14 bài với môi trường phù hợp, gồm DuckDB, DuckLake, JDBC, phiên PostgreSQL, truy vấn workspace và .NET F# / VB. Một số bài backend tự trả về nếu thiếu máy chủ, nên số báo đạt của cargo không dùng để xác nhận kết nối từng nhà cung cấp.

## Kiểm thử mở rộng trên Windows ngày 13/12/2026

Kết quả dưới đây cập nhật các hàng Run, Debug, Remote và Database ở trên. Kiểm thử tự động gọi logic Rust của Osiris, chưa kiểm tra thủ công mọi nút trên Win32.

| Phạm vi | Kết quả và giới hạn |
| --- | --- |
| Debug Python | debugpy dừng trong module, tiếp tục đến khi kết thúc. |
| Debug Go | Delve 1.25.2 và Go 1.24.5. Tệp .go đơn lẻ hoặc Go Build có Run after build và không có Go tool arguments. Cần dlv.exe và go.exe trên PATH. |
| Debug C# | netcoredbg 3.2 và .NET 8. Dùng Program với executable dotnet, đối số đầu tiên là đường dẫn DLL đã build và có PDB. Cần netcoredbg.exe và runtime tương ứng. Chưa tự build từ .csproj. |
| Kiểm thử DAP | Với Go và C#, dừng đúng dòng, đọc Watch answer bằng 41, Step Over, đọc 42, Continue đến khi kết thúc. Chưa xác nhận Debug Java, Node.js, PHP hay các runtime khác. |
| SSH | OpenSSH kết nối máy chủ AsyncSSH trên loopback, kiểm tra host key, khóa người dùng và dấu nháy trong đường dẫn. Máy chủ kiểm tra câu lệnh và trả danh sách mẫu. Chưa thử truyền tệp. |
| Docker | Docker CLI 27.5.1 gọi API mô phỏng 1.47 để liệt kê, lọc theo tên và trả danh sách rỗng. Chưa chạy container, build image hay Compose trên Engine thật. |
| GitHub | Kiểm tra cờ và trường JSON theo gh 2.78, đọc API công khai của cli/cli riêng. Chưa có phiên gh đã đăng nhập để kiểm tra end-to-end. |

### Mức kiểm tra 22 mẫu Database

Tất cả 22 mẫu đã qua kiểm tra tạo, sửa và mở lại. Các thử nghiệm tương thích bên dưới tắt SSL, dùng cổng loopback và tài khoản ngắn hạn. Chúng không xác nhận TLS, đăng nhập hoặc SQL đặc thù của nhà cung cấp.

| Mẫu | Đích đã dùng |
| --- | --- |
| PostgreSQL, MariaDB, MySQL | PostgreSQL 16, MariaDB 11.4.5, MySQL Community 8.4.11 tương ứng. Thử mật khẩu sai và đúng, kiểm tra Test không tự lưu, lưu và đọc lại, SELECT 42, schema, ngắt kết nối. |
| SQLite, DuckDB, Custom JDBC | SQLite cục bộ, DuckDB JDBC 1.5.6.0 và JDBC với H2, SQLite. Bao gồm kiểm thử backend riêng. |
| Amazon Redshift, CockroachDB, Greenplum, Neon, Supabase, TimescaleDB, YugabyteDB | PostgreSQL 16 tạm, cùng chuỗi thao tác trên. |
| Amazon Aurora MySQL, OceanBase, SingleStore, StarRocks, TiDB | MariaDB 11.4.5 tạm, cùng chuỗi thao tác trên. |
| Microsoft SQL Server, Oracle, Snowflake | Chưa xác nhận kết nối thành công tới máy chủ thật. |

### Kết quả chạy lại

- 105 bài ứng dụng gồm 104 bài chạy tuần tự và 1 bài CLI dùng máy chủ tạm riêng. Bài Diff 60.000 dòng vượt ngưỡng 3 giây một lần khi chạy song song với build, sau đó đạt ba lần độc lập và trong bộ tuần tự. Không thay đổi ngưỡng.
- Backend có 873 bài đạt trong lượt mặc định. 19 bài bổ sung đạt với môi trường riêng, gồm 10 JDBC, 2 DuckDB và workspace, 2 phiên PostgreSQL, 1 F# và VB, 3 Maven và Gradle, 1 Windows Credential Manager. Tổng 892 bài backend. Lượt sau đã đạt thêm 8 bài, còn 2 bài Snowflake cần tài khoản thật.
- Maven 3.9.11 và Gradle 8.14.3 trên JDK 21 đã đóng gói WAR thành công khi cache có ký tự Unicode. Trên Windows, thư mục cache dùng bí danh ngắn nếu hệ thống tệp hỗ trợ. Chưa xác nhận trên ổ đĩa tắt tên 8.3.
- Kiểm thử máy chủ dùng dữ liệu tạm. Không dùng thông tin kết nối của người dùng. Các adapter, CLI và bộ máy chủ tải riêng cho đợt kiểm thử không nằm trong gói ứng dụng.

### Kiểm thử bổ sung ngày 13/12/2026

- ClickHouse 25.8.12.129 chạy trong QEMU. Hai bài có tên cloud dùng HTTPS qua proxy TLS cục bộ với CA riêng qua CLICKHOUSE_TEST_CA_FILE. Chưa kiểm thử dịch vụ ClickHouse Cloud.
- Đã thử trạng thái phiên HTTP, bảng tạm và DDL, hai console đồng thời, hủy truy vấn, đọc metadata và kết quả qua JDBC 0.9.2 kèm slf4j-api 2.0.17.
- Ba bài workspace kiểm tra giới hạn, độ chính xác và JOIN giữa ClickHouse, PostgreSQL 16, SQLite và DuckDB JDBC 1.5.6.0. Đã chạy cả fixture_writer và fixture_strict cho bài đọc nguồn.
- Bộ mặc định ide-db đạt 294 bài unit và 76 bài tích hợp. Chạy riêng 8 bài ClickHouse đều đạt.
- Hai bài Snowflake dừng ở bước đọc OSIRIS_TEST_SNOWFLAKE_ACCOUNT. Cần thêm OSIRIS_TEST_SNOWFLAKE_USER và OSIRIS_TEST_SNOWFLAKE_KEY_FILE trỏ tới khóa đã đăng ký cho tài khoản thử. Không lưu khóa vào kho mã.
## Native Debug on Windows

Adapters start only when debugging. No adapter is bundled with the editor.

| Entry point | Runtime and adapter | Tested scope |
|---|---|---|
| Current .js or .ts, Node configuration with default interpreter and options | Node 22.16 and standalone js-debug 1.100.0, OSIRIS_JS_DEBUG points to src/dapDebugServer.js | Single Node target, erasable TypeScript syntax |
| Program with absolute path to a native .exe | CodeLLDB 1.12.3, codelldb.exe on PATH with sibling LLVM distribution | C, C++ and Rust built with debug symbols, no automatic rebuild |
| Current .java | JDK 21, OSIRIS_JAVA_DEBUG points to the folder built with python java/osiris-debug/build.py NEW_DIRECTORY | Single default-package class named after the file, local variable names in Watch |
| Current .php | PHP CLI 8.3 with Xdebug 3, Node, OSIRIS_PHP_DEBUG points to out/phpDebug.js from xdebug.php-debug 1.40.2 | Local CLI, Watch uses $answer |
| Current .rb | Ruby 4.0.10 with debug 1.11.1 | Local script via rdbg loopback |
| Current .go | Go and Delve on PATH | Single source file |
| Program with dotnet followed by DLL path | .NET 8 and netcoredbg on PATH | C# Debug assembly and portable PDB |
| Python | Python interpreter with debugpy | Module breakpoint and environment |

To rerun, copy fixtures/osiris-dap to a clean temporary directory. Set OSIRIS_DAP_FIXTURES to that absolute path and OSIRIS_TEST_PYTHON to the Python executable. In that directory run these commands in an x64 MSVC developer shell.

    cl /Zi /Od ctest.c
    cl /Zi /Od cpptest.cpp
    rustc -g probe.rs
    dotnet build probe.csproj --disable-build-servers

From the repository root run cargo test --locked -p osiris model::dap -- --ignored --test-threads=1. The probes check breakpoint location, Watch 41, Step Over, Watch 42 and Continue to termination. The separate Python probe checks a breakpoint and continuation. These exercise the Rust DAP client independently of the Windows UI. They do not cover every project type, remote debugging, exception handling or multiple simultaneous targets.

## Win32 Run/Debug and Commit verification, 2026-12-13

The configuration chooser lists configurations saved for the project. Use Edit Configurations and the plus button for the 46 registered types. Registration tests check the IDs, independently of runtime availability.

The Win32 render test exercises an inside click, outside dismissal of Current File and two successive outside clicks for Add New Configuration and its parent. It runs in light and dark at two sizes. Windows caption buttons require matching press and release targets.

Git tests use temporary repositories. Coverage includes nested roots, Unicode names, checked files, partial staging, rollback, stash with untracked files and selection of a literal bracketed filename. Push and external message generation were not exercised.

Run the debugger integration tests with an isolated OSIRIS_DATA, matching SDKs on PATH, a temporary build cache and an empty OSIRIS_E2E_ONLY. Set OSIRIS_E2E_REUSE=1 to reuse previously provisioned test adapters. Unset it to exercise installation.

    cargo test -p osiris model::dap::e2e_ -- --ignored --nocapture --test-threads=1

Verified with existing test adapters in a Vietnamese path on Windows. Launch probes covered Python, JavaScript, TypeScript, Go, Java (including packages, Maven, Gradle), PHP, Ruby, C#, Rust, C and C++. Attach probes covered Python in both directions, Go, Node, PHP and JVM on loopback. A separate browser probe used Edge. The checks include breakpoint and step locations and Watch values 41 then 42. These results do not establish remote network, Godot, or every configuration type's runtime behavior.

## Windows agents and plugins (2026-12-14)

Agents is tool window 36. Open a project, then use New Task on the title bar. Its arrow chooses a provider. Ctrl+Alt+S opens Settings. Coding Agents under Agents manages CLI commands, sign-in and API keys. Adding a custom agent requires an ACP-compatible program. MCP Servers supplies tools to supported sessions. Start a new session after changing the enabled servers.

The CLI owns account sign-in. Saving a Codex API key also runs codex login --with-api-key and can change the account used outside Osiris. Removing the Osiris key does not log out the CLI. Environment and header values for MCP use Windows Credential Manager. Avoid putting tokens in URL or command arguments.

Open Plugins from the title bar gear. Marketplace uses the OpenIDEA index and chooses a version per plugin. Installed lists available commands and themes. Bundled manages built-in tools. Theme application is session-only. The host supports a subset of the OpenIDEA API. Web views, arbitrary IDE integrations and IntelliJ JVM plugins are unsupported. An API-compatible index entry alone does not establish that a plugin works. Marketplace downloads are checked against the index and signed package before permission review.

Each integration test runs in a separate process. Leave OSIRIS_AGENT_E2E unset for the local Python ACP fixture. Setting it to a live provider can consume account quota and the test automatically accepts permission requests, so use a disposable test account only.

    cargo test --release -p osiris
    cargo test --release -p osiris agents_window_flow -- --ignored --nocapture
    cargo test --release -p osiris agent_e2e -- --ignored --nocapture
    cargo test --release -p osiris mcp_stdio_cycle -- --ignored --nocapture
    cargo test --release -p osiris live_plugin_cycle -- --ignored --nocapture

The default suite passed 152 tests. The four separate tests passed with a hidden Win32 window, two streamed turns from a local fixture, MCP tool discovery with temporary credentials, and a signed OiCamelCase download, edit, disable and uninstall. The index returned 267 distinct offers. Separate initialization probes used Claude Code 2.1.330, Codex 0.177.4, Gemini 0.73.0 and Grok 1.0.112 without model requests. No live billing, provider authentication or remote MCP endpoint was tested.
