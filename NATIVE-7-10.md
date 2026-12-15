# Osiris Win32 — nhóm 7–10

## Kiểm thử ngày 15/12/2026

- [172 bài mặc định](target/hidden-e111f3336f8741d09f943ed4b3922684.log) đạt, gồm kiểm tra khung của 44 công cụ, menu chuột phải, hộp thoại xác nhận, HTTP cục bộ và đọc notebook.
- Chạy thêm [Python](target/hidden-93c4424683b0478cb7fe6c8be95090ff.log) và [Remote CLI](target/remote27result.log). Docker và SSH dùng máy chủ mô phỏng cục bộ, gh chỉ kiểm tra tham số qua help. Còn 23 bài tích hợp chưa chạy lại.
- [Maven và Gradle](target/jvm710.log) chạy offline trên project tạm ngoài giao diện. [Script Python](target/sample710.log) thu được 24 mẫu với hai hàm lồng nhau.
- [Build release](target/release710.log) thành công, 77 cảnh báo ở binary. SHA-256 bản cài và bản release cùng là `29E8DC3EB2F642EA19ACB5626EEA8D708F9E841C8342FF32C48A972B46419570`. Chưa mở lại file cài, chưa đo RAM, chưa kiểm tra trực tiếp tài khoản GitHub, Docker, SSH, Flutter hay sbt thật.

Mở các công cụ từ View → Tool Windows hoặc dấu ba chấm ở thanh bên. Hộp thoại tích hợp có thể yêu cầu công cụ dòng lệnh tương ứng trên PATH. Các lệnh chạy trong thư mục project hiện tại.

## 7. Docker, GitHub và SSH

- Services → Refresh liệt kê container. Chọn một dòng để xem 200 dòng log gần nhất, một mẫu CPU/RAM hoặc danh sách tiến trình. Start, Stop và Restart cần xác nhận. Bấm Back để về bảng rồi Refresh để đọc trạng thái mới.
- Pull Requests có Comments, Diff và Checks. GitHub Issues có Comments. Add comment yêu cầu xác nhận trước khi đăng. GitHub Actions có Jobs và Log. Các thao tác dùng gh với tài khoản CLI hiện tại.
- Remote Host dùng ssh ở chế độ batch. Nhấp đúp thư mục để đi xuống và Parent để đi lên. Máy từ xa cần hỗ trợ ls -1Ap. Chưa hỗ trợ đồng bộ hai chiều hoặc chỉnh sửa file từ xa.

## 8. Kiểm thử và phân tích

- Unit Tests chạy pytest. Trên khung rộng hơn 490 đơn vị giao diện, bảng trạng thái nằm cạnh console. Nhấp đúp để mở file. Thanh công cụ có Copy test report as TSV.
- Coverage cho sắp xếp theo tỷ lệ, số câu lệnh thiếu hoặc file. Cần coverage.py.
- Profiler → Statistics dùng cProfile. Chọn Total time, Self time hoặc Calls để sắp xếp. Nhấp đúp để vào dòng khai báo.
- Profiler → Flame Graph rồi Profile chạy lại script và lấy mẫu ngăn xếp luồng chính với khoảng chờ 10 ms. Chiều rộng là tỷ lệ mẫu, bao gồm thời gian chờ. Nhấp một khối để đi tới mã nguồn. Giới hạn 128 tầng, 1.500 ngăn xếp khác nhau, 10.000 nút. Script ngắn có thể kết thúc trước khi có mẫu.
- Plots hỗ trợ thu phóng và Fit. Chưa có trình xem snapshot, cây coverage nhiều phiên hoặc trình phân tích mọi ngôn ngữ.

## 9. Welcome và xem file

- Khi chưa mở project hoặc file, vùng editor rộng từ 520 và cao từ 200 đơn vị giao diện sẽ hiện Projects, Customize, Plugins, New Project, Open, Open File và các project gần đây vừa với khung.
- New Project tạo thư mục mới với đường dẫn tuyệt đối, thư mục cha phải tồn tại. Customize và Plugins mở trang Settings tương ứng. Chưa có wizard chọn template.
- Notebook → Preview đọc file ipynb đã lưu, tối đa 16 MiB và 5.000 cell. Chọn View cell để đọc mã. Chưa hỗ trợ sửa và chạy từng cell hoặc render output.

## 10. Công cụ dự án

- Maven, Gradle, sbt, Flutter có danh sách tác vụ thường dùng. Nhấp một lần để chọn, nhấp đúp hoặc Run để chạy. Maven và Gradle ưu tiên wrapper trong project. Chỉ chạy trên project tin cậy.
- Dependency Analyzer chọn công cụ ở thư mục gốc theo thứ tự Maven, Gradle, sbt, Flutter, Cargo, npm rồi pip. Kết quả là văn bản của CLI. Với pip, danh sách phản ánh môi trường Python đã chọn.
- Endpoints → Scan quét file đã lưu theo quy tắc bỏ qua của tìm kiếm project. Nhận diện một số mẫu khai báo một dòng trong Python, Java, Kotlin, JS và TS, tối đa 5.000 dòng kết quả. ANY là phương thức chưa xác định. Nhấp đúp để vào mã nguồn. Chưa suy ra URL ghép từ tiền tố hoặc biến.
- HTTP Client dùng curl.exe. URL đơn lẻ gửi GET, có nội dung JSON gửi POST. Ctrl+Enter để gửi từ ô JSON. Giới hạn 30 giây và 2 MiB theo curl. Chưa có quản lý môi trường hoặc xác thực. Tránh nhập bí mật vì URL và JSON được truyền qua tham số dòng lệnh.
- Chưa có Flutter Property Editor, Widget Preview, Ports và trình so sánh thư mục. Các công cụ mới dùng chung thành phần Win32 của Osiris. Chưa xác nhận giống OpenIDEA từng pixel.
