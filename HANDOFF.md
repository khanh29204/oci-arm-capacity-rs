# HANDOFF – tiến độ chuyển `oci-arm-host-capacity` (PHP) sang Rust

Repo gốc (PHP): `khanh29204/oci-arm-host-capacity`. Repo mới (Rust, private): `khanh29204/oci-arm-capacity-rs`.
Code hiện nằm trên branch `claude/brave-albattani-dd0s9e` (repo mới chưa có `main`).

## Yêu cầu của người dùng (đã chốt)
1. Repo mới viết bằng Rust, tên do Claude đặt → `oci-arm-capacity-rs`.
2. Container **chạy liên tục**, không thoát và để Docker restart như bản PHP.
3. Telegram **chỉ báo khi tạo máy thành công**. Tin nhắn phải rõ ràng hơn JSON thô (đã làm: HTML, tiếng Việt).
4. **Giữ tất cả tính năng** của bản PHP, bao gồm cache AD ra file để không mất khi container restart.
5. Tạo xong một máy thì **tiếp tục chạy đến khi đủ `OCI_MAX_INSTANCES`**.
6. Xử lý rate limit (429) của Oracle tự động và chuẩn hơn, không phải `docker compose down`.
7. Trả lời bằng tiếng Việt. Hỏi lại khi thiếu thông tin và **đợi trả lời rồi mới code**.

## Đã làm
- Tạo repo private `khanh29204/oci-arm-capacity-rs`.
- `Cargo.toml`: tokio, reqwest 0.12 (rustls), rsa 0.9 + sha2, serde/serde_json, chrono, httpdate, dotenvy, base64.
- `src/oci.rs`: tự ký request OCI (HTTP Signature `rsa-sha256`; GET ký `date (request-target) host`, POST ký thêm `content-length content-type x-content-sha256`). Đọc key PKCS#8 và PKCS#1, bỏ được dòng `OCI_API_KEY` thừa ở cuối file .pem. Phân loại lỗi thành `RateLimited` (429, đọc header `Retry-After`), `Http`, `Network`. Có `is_out_of_capacity()`.
- `src/main.rs`:
  - Vòng lặp vô hạn: ListInstances → nếu đã đủ max thì ngủ `FULL_CHECK_INTERVAL` (mặc định 3600s) rồi kiểm tra lại (máy bị xoá sẽ được tạo lại). Nếu chưa đủ: thử LaunchInstance lần lượt từng AD, giữa các AD chờ `AD_INTERVAL` (16s). Hết capacity ở mọi AD thì chờ `RETRY_INTERVAL` (60s).
  - Rate limit: chờ `TOO_MANY_REQUESTS_TIME_WAIT * 2^n`, tối đa `TOO_MANY_REQUESTS_MAX_WAIT` (3600), không ngắn hơn `Retry-After`, cộng thêm ngẫu nhiên tối đa 10%. Gọi API thành công thì reset `n`. Thời điểm hết chờ được lưu vào file, nên restart vẫn tiếp tục chờ đúng.
  - Lỗi khác (sai cấu hình hoặc lỗi mạng): log rồi chờ `ERROR_INTERVAL` (60s). Thiếu biến bắt buộc hoặc cấu hình boot volume sai: thoát với mã 1.
  - Lưu trạng thái ra `$DATA_DIR/state.json` (mặc định `.`), ghi qua file tmp rồi rename: cache AD (key = sha256 của region|tenancy|user), `rate_limit_until`, `rate_limit_streak`, số lần thử và thời điểm bắt đầu tính (để đưa vào tin Telegram).
  - Telegram: gửi HTML gồm tên máy, shape/OCPU/RAM, region, AD, trạng thái, số máy x/max, số lần thử và tổng thời gian, OCID, link Console, nhắc gán IP public. Thử gửi lại 3 lần.
  - Giữ các tính năng cũ: `OCI_BOOT_VOLUME_SIZE_IN_GBS`, `OCI_BOOT_VOLUME_ID` (bắt buộc đúng 1 AD), `OCI_AVAILABILITY_DOMAIN` (thêm: nhận danh sách cách nhau bởi dấu phẩy), `CACHE_AVAILABILITY_DOMAINS`, private key là đường dẫn hoặc URL http(s), `OCI_MAX_INSTANCES`, `OCI_SHAPE`, file env truyền qua tham số (`oci-arm-capacity .env.acc1`).
  - Bắt SIGTERM để `docker stop` dừng ngay.
  - 1 unit test cho `backoff` và `is_out_of_capacity`.
- `cargo build --release` và `cargo test` (1 test) **đều pass**.

## Chưa làm (việc tiếp theo)
1. Chạy `cargo clippy`, sửa cảnh báo nếu có.
2. `Dockerfile` multi-stage: `rust:1-alpine` (cài `musl-dev`) build, rồi `alpine:3` + `tzdata ca-certificates`, `WORKDIR /data`, `ENTRYPOINT ["oci-arm-capacity"]`.
3. `docker-compose.yml`: `restart: unless-stopped`, `env_file: .env`, `environment: OCI_PRIVATE_KEY_FILENAME=/oci/api_key.pem, DATA_DIR=/data, TZ=Asia/Ho_Chi_Minh`, volumes `${OCI_PRIVATE_KEY_FILENAME_HOST:?}:/oci/api_key.pem:ro` và `./data:/data`.
4. `.env.example`: copy từ repo PHP, thêm `TOO_MANY_REQUESTS_MAX_WAIT`, `RETRY_INTERVAL`, `AD_INTERVAL`, `ERROR_INTERVAL`, `FULL_CHECK_INTERVAL`, `DATA_DIR`, `TELEGRAM_BOT_API_KEY`, `TELEGRAM_USER_ID`.
5. `.github/workflows/docker-publish.yml`: copy từ repo PHP (build multi-arch amd64/arm64 lên GHCR). Bản arm64 build qua QEMU sẽ chậm.
6. `README.md` tiếng Việt: cấu hình, chạy, ý nghĩa các biến, cách hoạt động của rate limit.
7. Test thật với tài khoản OCI (chưa test được vì không có credentials), nhất là phần ký request và tin Telegram.
8. Hỏi người dùng: có cần đẩy lên `main` hay tạo PR không. Có cần thêm nhãn tài khoản vào tin Telegram khi chạy nhiều tài khoản không (chưa làm, YAGNI).

## Ghi chú
- Mạng tạo máy để `assignPublicIp: false`, giống bản PHP.
- Người dùng có hỏi phiên này chạy trên "Claude thường hay duet". Claude không biết "duet" là gì nên đã hỏi lại, người dùng chưa trả lời.
