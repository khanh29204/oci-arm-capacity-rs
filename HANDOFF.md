# HANDOFF – tiến độ chuyển `oci-arm-host-capacity` (PHP) sang Rust

Repo gốc (PHP): `khanh29204/oci-arm-host-capacity`. Repo mới (Rust, private): `khanh29204/oci-arm-capacity-rs`.
Code gốc nằm trên branch `claude/brave-albattani-dd0s9e`; phần Docker/README/workflow nằm trên `claude/project-thread-36hhld` (tách từ nhánh đó). Repo chưa có `main`.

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

## Đã làm thêm (phiên 2026-12-13, nhánh `claude/project-thread-36hhld`)
- `cargo clippy --all-targets`: không có cảnh báo, không phải sửa gì.
- `Dockerfile` multi-stage: `rust:1-alpine` + `musl-dev` build (cache lớp dependency riêng), chạy trên `alpine:3` + `ca-certificates tzdata`, `WORKDIR /data`, `ENTRYPOINT ["oci-arm-capacity"]`.
- `docker-compose.yml`: dùng image `ghcr.io/khanh29204/oci-arm-capacity-rs:latest` (có dòng `build: .` comment sẵn), `restart: unless-stopped`, `env_file: .env`, đặt `OCI_PRIVATE_KEY_FILENAME=/oci/api_key.pem`, `DATA_DIR=/data`, `TZ=Asia/Ho_Chi_Minh`, mount key `:ro` và `./data:/data`.
- `.env.example`: từ bản PHP, chú thích tiếng Việt, thêm biến Telegram, các biến thời gian chờ và `DATA_DIR`.
- `.github/workflows/docker-publish.yml`: copy nguyên từ bản PHP (amd64 + arm64 qua QEMU, đẩy GHCR khi push `main` hoặc tag `v*`, PR vào `main` chỉ build).
- `README.md` tiếng Việt: chuẩn bị key, chạy bằng compose hoặc trực tiếp, nhiều tài khoản, bảng biến môi trường, cách hoạt động, rate limit, gán IP public.

## Chưa làm / chưa kiểm chứng
1. **Chưa build thử được Docker image**: sandbox không tải được gói Alpine. Lần đầu chạy workflow (hoặc `docker compose up --build`) sẽ là lần kiểm chứng đầu tiên.
2. Repo chưa có `main` (nhánh mặc định đang là `claude/brave-albattani-dd0s9e`), nên workflow chưa chạy. Cần tạo `main` thì image mới được đẩy lên GHCR với tag `latest`.
3. Test thật với tài khoản OCI (ký request, ListInstances, LaunchInstance, tin Telegram).
4. Câu hỏi còn chờ người dùng: (a) gộp vào `main` thế nào (đẩy thẳng hay mở PR); (b) có thêm tên tài khoản vào tin Telegram khi chạy nhiều tài khoản không (chưa làm).
5. `cargo fmt --check` báo khác biệt (code dùng dòng dài). Chưa format vì không ai yêu cầu.

## Ghi chú
- Mạng tạo máy để `assignPublicIp: false`, giống bản PHP.
- Người dùng có hỏi phiên này chạy trên "Claude thường hay duet". Claude không biết "duet" là gì nên đã hỏi lại, người dùng chưa trả lời.

## Phiên 2026-12-13 (2): chia module, workflow, so với PHP
- Đã tạo `main` từ commit Rust port (77f1111) và mở PR #1 từ `claude/project-thread-36hhld`.
- Chia `src/main.rs` thành: `main.rs` (vòng lặp), `config.rs` (đọc/kiểm tra env), `launcher.rs` (đếm máy, AD, LaunchInstance), `state.rs` (state.json), `telegram.rs` (tin nhắn), `util.rs` (env, backoff, jitter), `oci.rs` (ký request). 7 unit test, clippy sạch.
- Dockerfile build native (không QEMU), copy cert/zoneinfo từ stage build.
- Workflow: chỉ chạy khi push `main` có đổi `src/**`, `Cargo.*`, `Dockerfile`, `.dockerignore` hoặc workflow; build amd64 (`ubuntu-latest`) và arm64 (`ubuntu-24.04-arm`) song song, cache GHA riêng từng arch, push theo digest rồi job `merge` gộp manifest multi-arch (tag `latest`, `main`, `sha-…`). Không chạy cho PR, không chạy cho tag.
- Runner `ubuntu-24.04-arm` cần repo public. Người dùng định chuyển repo sang public.
- So với bản PHP: không thiếu tính năng nào (body LaunchInstance giống, chỉ bỏ `definedTags`/`freeformTags` rỗng).

