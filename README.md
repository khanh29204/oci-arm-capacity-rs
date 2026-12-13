# oci-arm-capacity-rs

Tự động thử tạo máy Oracle Cloud Always Free (ARM `VM.Standard.A1.Flex`, 4 OCPU / 24 GB) cho đến khi Oracle có capacity. Viết lại bằng Rust từ [oci-arm-host-capacity](https://github.com/khanh29204/oci-arm-host-capacity) (PHP).

Khác bản PHP:

- Chạy liên tục trong một tiến trình, không cần cron hay để Docker restart.
- Tạo xong một máy thì chạy tiếp đến khi đủ `OCI_MAX_INSTANCES`. Đủ rồi thì vẫn kiểm tra định kỳ, máy bị xoá sẽ được tạo lại.
- Bị rate limit (429) thì tự chờ, thời gian chờ tăng dần, không cần `docker compose down`.
- Telegram chỉ báo khi tạo máy thành công, tin nhắn tiếng Việt dễ đọc.
- Cache AD và trạng thái chờ rate limit lưu ra `state.json`, restart container không mất.
- Image Docker khoảng vài MB, không cần PHP hay composer.

## Chuẩn bị

1. Tạo API key trên OCI Console: biểu tượng tài khoản → **User Settings** → **API keys** → **Add API Key** → **Generate API Key Pair** → tải private key (`.pem`) → **Add**. Ô xem trước sau khi thêm có sẵn `user`, `fingerprint`, `tenancy`, `region`.
2. Lấy `OCI_SUBNET_ID` và `OCI_IMAGE_ID`: trên Console vào **Compute → Instances → Create Instance**, chọn image, shape và subnet, tick **Do not assign a public IPv4 address**. Mở DevTools tab Network rồi bấm **Create** (thường sẽ báo hết capacity). Tìm request `/instances` bị lỗi, **Copy as cURL**, lấy `subnetId` và `imageId` trong phần body. Nếu chưa có subnet, tạo trước một máy `VM.Standard.E2.1.Micro`.
3. Copy file cấu hình:

```bash
cp .env.example .env
```

Điền các biến trong `.env` (xem bảng bên dưới).

## Chạy bằng Docker Compose

Đặt `OCI_PRIVATE_KEY_FILENAME_HOST` trong `.env` là đường dẫn file `.pem` trên máy host, rồi:

```bash
docker compose up -d
docker compose logs -f
```

Repo này private nên image trên GHCR cũng private. Cần đăng nhập một lần trước khi kéo image:

```bash
echo <GITHUB_TOKEN có quyền read:packages> | docker login ghcr.io -u khanh29204 --password-stdin
```

Hoặc tự build: bỏ comment dòng `build: .` trong `docker-compose.yml` rồi chạy `docker compose up -d --build`.

Trạng thái lưu trong `./data/state.json`. Xoá file này để reset cache AD, bộ đếm số lần thử và thời gian chờ rate limit.

## Chạy trực tiếp

```bash
cargo build --release
./target/release/oci-arm-capacity            # đọc .env ở thư mục hiện tại
./target/release/oci-arm-capacity .env.acc1  # chỉ định file env khác
```

### Nhiều tài khoản

Mỗi tài khoản một file env và một thư mục `DATA_DIR` riêng, chạy mỗi tài khoản một tiến trình hoặc một service trong compose (mỗi service có `env_file` và volume `data` riêng). Tin Telegram tự ghi tên tenancy lấy từ Oracle nên biết máy được tạo cho tài khoản nào; muốn tên khác thì đặt `ACCOUNT_NAME`.

## Biến môi trường

| Biến | Bắt buộc | Mặc định | Ý nghĩa |
|---|---|---|---|
| `OCI_REGION` | Có | | Region, ví dụ `ap-singapore-1` |
| `OCI_USER_ID` | Có | | OCID user |
| `OCI_TENANCY_ID` | Có | | OCID tenancy (cũng dùng làm compartment) |
| `OCI_KEY_FINGERPRINT` | Có | | Fingerprint của API key |
| `OCI_PRIVATE_KEY_FILENAME` | Có | | Đường dẫn file `.pem` hoặc URL http(s). Compose tự đặt `/oci/api_key.pem` |
| `OCI_PRIVATE_KEY_FILENAME_HOST` | compose | | Đường dẫn `.pem` trên host để mount vào container |
| `OCI_SUBNET_ID` | Có | | OCID subnet |
| `OCI_IMAGE_ID` | Có* | | OCID image. *Không cần nếu dùng `OCI_BOOT_VOLUME_ID` |
| `OCI_SSH_PUBLIC_KEY` | | | Nội dung SSH public key, một dòng |
| `OCI_SHAPE` | | `VM.Standard.A1.Flex` | Shape máy |
| `OCI_OCPUS` | | `4` | Số OCPU |
| `OCI_MEMORY_IN_GBS` | | `24` | RAM (GB) |
| `OCI_MAX_INSTANCES` | | `1` | Tạo đến khi đủ số máy này (cùng shape, chưa TERMINATED) |
| `OCI_AVAILABILITY_DOMAIN` | | | Để trống thì tự lấy qua API. Nhiều AD cách nhau bởi dấu phẩy |
| `CACHE_AVAILABILITY_DOMAINS` | | tắt | `1` để lưu danh sách AD vào `state.json` |
| `OCI_BOOT_VOLUME_SIZE_IN_GBS` | | | Dung lượng boot volume (50–200 với ARM) |
| `OCI_BOOT_VOLUME_ID` | | | Dùng boot volume có sẵn thay image. Phải đặt đúng 1 AD, không dùng chung với `OCI_BOOT_VOLUME_SIZE_IN_GBS` |
| `ACCOUNT_NAME` | | tên tenancy | Tên tài khoản hiện trong tin Telegram và log. Để trống thì lúc khởi động tự lấy tên tenancy (Cloud account name) từ Oracle; không được thì lấy tên user API, rồi đến đuôi file env (`.env.acc1` → `acc1`) |
| `TELEGRAM_BOT_API_KEY` | | | Token bot Telegram |
| `TELEGRAM_USER_ID` | | | Chat ID nhận tin |
| `TOO_MANY_REQUESTS_TIME_WAIT` | | `60` | Thời gian chờ đầu tiên khi bị 429 (giây) |
| `TOO_MANY_REQUESTS_MAX_WAIT` | | `3600` | Thời gian chờ tối đa khi bị 429 (giây) |
| `RETRY_INTERVAL` | | `60` | Hết capacity ở mọi AD thì chờ bao lâu (giây) |
| `AD_INTERVAL` | | `16` | Chờ giữa các AD trong một lượt (giây) |
| `ERROR_INTERVAL` | | `60` | Lỗi khác thì chờ bao lâu (giây) |
| `FULL_CHECK_INTERVAL` | | `3600` | Đủ máy rồi thì bao lâu kiểm tra lại (giây) |
| `DATA_DIR` | | `.` | Thư mục chứa `state.json`. Compose đặt `/data` |
| `TZ` | | | Múi giờ trong log. Compose đặt `Asia/Ho_Chi_Minh` |

## Cách hoạt động

Mỗi vòng lặp:

1. Gọi ListInstances, đếm số máy cùng shape chưa bị TERMINATED.
2. Đủ `OCI_MAX_INSTANCES` thì ngủ `FULL_CHECK_INTERVAL` rồi kiểm tra lại.
3. Chưa đủ thì gọi LaunchInstance lần lượt ở từng AD, giữa các AD chờ `AD_INTERVAL`.
   - Thành công: gửi Telegram, quay lại bước 1 để tạo máy tiếp theo nếu còn thiếu.
   - Hết capacity ở mọi AD: chờ `RETRY_INTERVAL` rồi thử lại.

Các thời gian chờ được cộng thêm ngẫu nhiên tối đa 10% để nhiều container không gọi Oracle cùng lúc.

### Rate limit (429)

Khi Oracle trả 429, chương trình chờ `TOO_MANY_REQUESTS_TIME_WAIT × 2^n` giây, với `n` là số lần bị 429 liên tiếp, tối đa `TOO_MANY_REQUESTS_MAX_WAIT`. Nếu Oracle gửi header `Retry-After` dài hơn thì chờ theo header. Gọi API thành công thì `n` về 0.

Với mặc định: 60s → 2 phút → 4 phút → 8 phút → … → tối đa 1 giờ.

Thời điểm hết chờ được lưu vào `state.json`, nên container restart giữa chừng vẫn chờ nốt phần còn lại thay vì gọi Oracle ngay.

### Thoát chương trình

### Định dạng log

Mỗi sự kiện một dòng: thời gian (ISO 8601, theo `TZ`), mức độ (`INFO`, `WARN`, `ERROR`), nội dung và các trường `key=value`. `INFO` ra stdout, `WARN`/`ERROR` ra stderr.

```
2026-12-13T16:03:00.123+07:00 INFO  Started account=mytenancy region=ap-singapore-1 shape=VM.Standard.A1.Flex ocpus=4 memory_gb=24 max_instances=1
2026-12-13T16:03:01.456+07:00 INFO  Launching instance attempt=1 ad=xyz:AP-SINGAPORE-1-AD-1 shape=VM.Standard.A1.Flex ocpus=4 memory_gb=24
2026-12-13T16:03:02.789+07:00 INFO  Out of capacity ad=xyz:AP-SINGAPORE-1-AD-1
2026-12-13T16:04:03.012+07:00 WARN  Rate limited by OCI streak=1 wait_s=63 detail="Too many requests for the user"
```

Lọc nhanh: `docker compose logs -f | grep -E "WARN|ERROR"`.

Thiếu biến bắt buộc, private key sai định dạng hoặc cấu hình boot volume sai: chương trình thoát với mã 1. Các lỗi khi gọi API (mạng, 4xx, 5xx không phải hết capacity) chỉ ghi log rồi chờ `ERROR_INTERVAL`, nên cần xem log nếu chạy lâu mà không thấy tạo được máy.

## Sau khi tạo máy

Máy được tạo **không có IP public** (giống bản PHP). Vào Console → máy vừa tạo → **Attached VNICs** → VNIC → **IPv4 Addresses** → sửa để gán **Ephemeral** hoặc **Reserved public IP**.

## Build image

Workflow `.github/workflows/docker-publish.yml` chỉ chạy khi `main` có thay đổi ở code, `Cargo.*`, `Dockerfile` hoặc chính workflow (sửa README hay nhánh khác thì không build). Hai bản `linux/amd64` và `linux/arm64` build song song trên runner thật của từng kiến trúc (arm64 dùng `ubuntu-24.04-arm`, cần repo public), mỗi bản có cache riêng, rồi gộp thành một image multi-arch trên `ghcr.io/khanh29204/oci-arm-capacity-rs` với tag `latest`, `main` và `sha-xxxxxxx`. Có thể chạy tay bằng nút Run workflow.
