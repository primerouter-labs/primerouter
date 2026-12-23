<div align="center">

<img src="assets/primerouter-mark.png" width="96" height="96" alt="PrimeRouter">

<h1>PrimeRouter</h1>

<p><strong>Маршрутизатор LLM API и маркетплейс мощностей, где оператор не видит ваши промпты, не может подменить модель и не имеет доступа к ключам поставщиков.</strong></p>

<p><code>Apache-2.0</code> &nbsp;·&nbsp; <code>Rust 2024</code> &nbsp;·&nbsp; <code>AMD SEV-SNP</code> &nbsp;·&nbsp; <code>Noise E2EE</code> &nbsp;·&nbsp; <code>Tauri v2</code></p>

<p>
  <a href="https://primerouter.com">Сайт</a> ·
  <a href="https://primerouter.com/ru/docs">Документация</a> ·
  <a href="https://primerouter.com/ru/primerouter/downloads">Загрузки</a> ·
  <a href="SECURITY.md">Безопасность</a>
</p>

<p><a href="https://github.com/primerouter-labs/primerouter">English</a> · <a href="README.zh-CN.md">简体中文</a> · <strong>Русский</strong></p>

</div>

---

## Что такое PrimeRouter?

PrimeRouter — это двусторонняя сеть маршрутизации LLM и API-шлюз:

- **Для разработчиков и ИИ-агентов:** подключите **Codex**, **Claude Code**, **Claude Desktop** или любой инструмент и SDK, совместимый с OpenAI / Anthropic, через локальный шлюз (`http://127.0.0.1:18000`), чтобы работать с объединённым пулом моделей по рыночной цене и в рамках вашего ценового лимита.
- **Для поставщиков аккаунтов (партнёров):** подключайте неиспользуемые API-ключи или официальные подписки к общему рынку или закрытым комнатам по приглашению, задавайте свои цены, лимиты параллельности и защиты, и получайте автоматические расчёты.

В этом репозитории находится открытая, критичная для безопасности часть PrimeRouter: **User Client**, **Partner Client**, **Attested Worker**, а также общие крейты **Core** и **Contracts**.

## Зачем такая архитектура?

Обычный LLM-прокси расшифровывает HTTPS в открытый текст на сервере оператора. Снаружи невозможно проверить, сохраняет ли он ваш исходный код и промпты, подменяет ли флагманскую модель на более дешёвую, подмешивает ли бесплатные аккаунты в платный пул или копирует ключи поставщиков. Даже публикация исходного кода на GitHub сама по себе не доказывает, какая именно сборка запущена на удалённом сервере прямо сейчас.

PrimeRouter разделяет **маршрутизацию** и **работу с открытым текстом**:

1. **Worker работает внутри аппаратного TEE AMD SEV-SNP.** Боевые Worker загружаются из воспроизводимого Unified Kernel Image (UKI) в конфиденциальной ВМ SEV-SNP, память которой зашифрована процессором и недоступна хосту и администраторам.
2. **Локальный клиент проверяет аттестацию первым.** Ни Claude Code, ни веб-страница не могут проверить TEE за вас. User Client и Partner Client работают на вашей машине, проверяют подписанный реестр TEE и аппаратную аттестацию Worker, и только после этого открывают сквозной зашифрованный сеанс Noise.
3. **Relay видит только шифротекст и метаданные.** Промпты, ответы и учётные данные поставщиков идут в сквозном шифровании между вашим устройством и аттестованным Worker. Relay занимается авторизацией, подбором маршрута, квотами и биллингом без ключей расшифровки.
4. **Квитанции об использовании подписываются внутри Worker.** Открытый хост Worker считывает фактическую модель, уровень и расход токенов напрямую из ответов провайдера и подписывает квитанцию, которую клиент проверяет локально.

### Сравнение подходов

| Критерий | Самостоятельный прокси / релей | Обычный LLM-шлюз / агрегатор | **PrimeRouter** |
| --- | --- | --- | --- |
| Запуск | Свои аккаунты и свой сервер | Вставить URL и API-ключ | Запустить лёгкий локальный клиент (Desktop / CLI / Docker) |
| Общий пул и рыночные цены | Нет (только свои аккаунты) | Да | Да (общий рынок + приватные комнаты) |
| Оператор видит промпты и код | Неприменимо (свой сервер) | **Да** (расшифровка на сервере) | **Нет** (Noise E2EE от вашей машины до SEV-SNP Worker) |
| Проверяемость модели и биллинга | На вашей стороне | **Нет** (чёрный ящик) | **Да** (аттестация воспроизводимого UKI + подписанные квитанции) |
| Изоляция ключей поставщиков | Хранятся на вашем сервере | Передаются оператору в открытом виде | Шифруются прямо в память SEV-SNP, недоступны Relay |
| Главный компромисс | Самостоятельная эксплуатация и ротация | Полное доверие оператору | Нужен локальный клиент (`127.0.0.1:18000`) |

## Архитектура и границы доверия

<img src="assets/architecture-ru.svg" alt="Архитектура и границы доверия PrimeRouter" width="100%">

| Компонент | Исходный код | Видит открытый текст запросов/ответов? | Видит учётные данные поставщиков? | Роль |
| --- | --- | --- | --- | --- |
| **User Client** | Открытый (этот репозиторий) | Да (ваше устройство) | Нет | Локальный шлюз OpenAI/Anthropic API, проверка аттестации TEE, Noise E2EE, проверка квитанций |
| **Partner Client** | Открытый (этот репозиторий) | Нет | Да (устройство поставщика) | Управление аккаунтами, синхронизация локального CLI, зашифрованная передача ключей проверенным Worker |
| **Attested Worker (хост)** | Открытый (этот репозиторий, воспроизводимый UKI) | Да (только память SEV-SNP) | Да (только память SEV-SNP) | Завершение E2EE, изоляция ключей, исходящий трафик к провайдерам, модерация ввода, учёт и подпись квитанций |
| **Relay** | Закрытый сервис | **Нет** (только шифротекст) | **Нет** | Аутентификация, маршрутизация, цены, квоты, биллинг, публикация подписанного реестра и конфигураций |
| **Модуль совместимости WASM** | Закрытый (песочница Worker) | Внутри песочницы Worker | **Нет** (изолирован хостом) | Преобразование протоколов и формирование запросов провайдеров; без доступа к ключам и подписи квитанций |
| **CPA Sidecar (только `kiro_cpa`)** | Открытый ([`primerouter-cpa`](https://github.com/primerouter-labs/primerouter-cpa)) | Только канал Kiro (память SNP) | Только ключи Kiro (память SNP, без диска) | Непривилегированный Go-процесс в том же TEE с исходящим мостом через Worker и подписью SHA-256 (подробнее в [SECURITY.md](SECURITY.md)) |
| **Поставщик модели** | Внешний сервис | Да (выполняет инференс) | Через аутентификацию провайдера | Итоговый вывод модели |

### Известные ограничения и закрытые компоненты

Чтобы границы доверия были полностью прозрачны, вот реальные компромиссы и закрытые части системы:

- **Модуль совместимости WASM пока закрыт:** API провайдеров, форматы потоковых событий и протоколы ИИ-агентов меняются очень быстро, тогда как боевые Worker работают исключительно в зашифрованной оперативной памяти TEE без записи на диск (перезапуск Worker стирает ключи из памяти и требует повторной загрузки с Partner Client). Вынесение преобразования протоколов и адаптации запросов в горячо обновляемый WASM-модуль позволяет быстро подстраиваться под изменения провайдеров без перезапуска Worker и смены измерения TEE.
  - *Ограничение:* поскольку модуль закрыт, внешние аудиторы не могут проверить его внутренний код преобразования, при этом он обрабатывает расшифрованные тела запросов и ответов внутри песочницы Worker.
  - *Что гарантирует открытый код:* открытый хост Worker изолирует WASM **без доступа к сети, диску и учётным данным поставщиков**; WASM не может подменить аккаунт или модель и **не может подделать квитанцию** (фактическая модель, уровень и токены считываются напрямую из ответов провайдера и подписываются открытым хостом Worker). Кроме того, поскольку **User Client** открыт, вы можете сами проверить, доработать и пересобрать его из исходников, чтобы локально логировать и сверять каждый ответ модели и подписанную квитанцию. Подробнее см. [Слой совместимости WASM](https://primerouter.com/ru/docs/wasm-compatibility-layer).
- **Сервис Relay закрыт:** аутентификация, маршрутизация, цены, квоты и биллинг выполняются в закрытом Relay, но у него нет ключей E2EE — он видит только шифротекст и метаданные маршрутизации/учёта.
- **Требуется локальный клиент:** в отличие от обычных прокси, где достаточно вставить удалённый URL и ключ, аппаратная аттестация и Noise E2EE должны завершаться на вашей машине, поэтому нужен локальный User Client или Partner Client.
- **Поставщик модели по-прежнему видит открытый текст:** сквозное шифрование защищает данные от Relay, но выбранный внешний провайдер всё равно получает запрос для инференса и возвращает ответ.

## Быстрый старт

### Использование моделей (User Client)

1. Скачайте **User Client** на [primerouter.com/ru/primerouter/downloads](https://primerouter.com/ru/primerouter/downloads) (настольное приложение, автономный CLI `primerouter-cli serve` или [Docker / Docker Compose](deploy/docker-compose/README.md)).
2. Создайте **Platform User Key** на сайте, войдите с ним в User Client и сохраните политику маршрутизации (адрес по умолчанию: `http://127.0.0.1:18000`). Клиент не перехватывает системный трафик — он обслуживает только запросы к этому локальному адресу.
3. Откройте раздел **Локальные агенты** в User Client и подключите **Codex**, **Claude Code** или **Claude Desktop** в один клик (клиент автоматически запишет внутренний локальный токен или запустит изолированный экземпляр Codex App / Claude Code, не затрагивая официальный вход), либо укажите локальный шлюз вручную в любом совместимом инструменте или SDK со своим Platform User Key:
   - OpenAI SDK / Codex: `http://127.0.0.1:18000/v1` (Chat Completions, Responses, Responses WebSocket, Models, Images)
   - Claude Code / Anthropic SDK: `http://127.0.0.1:18000` (`/v1/messages`)

```sh
curl http://127.0.0.1:18000/v1/responses \
  -H "Authorization: Bearer YOUR_PLATFORM_USER_KEY" \
  -H "Content-Type: application/json" \
  -d '{"model":"YOUR_AVAILABLE_MODEL","input":"Reply only OK","stream":false}'
```

### Подключение аккаунтов (Partner Client)

1. Установите **Partner Client** (настольное приложение, автономный CLI `primerouter-partner-cli` на `http://127.0.0.1:18090` или [Docker / Docker Compose](deploy/docker-compose/README.md)) и войдите с Partner API Key.
2. Импортируйте аккаунты или синхронизируйте локальный вход официального CLI — после локальной проверки учётные данные шифруются напрямую для аттестованных Worker.
3. Настройте ценовые множители, лимиты и область поставки (общий рынок или приватные комнаты), затем включите планирование.

Полная документация для пользователей и партнёров доступна на [primerouter.com/ru/docs](https://primerouter.com/ru/docs).

## Независимая проверка

- **Пересборка и проверка релизов Worker:** следуйте [docs/BUILDING-WORKER.ru.md](docs/BUILDING-WORKER.ru.md), чтобы пересобрать Worker ELF, initrd и UKI EFI из зафиксированных входных данных, пересчитать измерение запуска AMD SEV-SNP и сверить его с подписанным реестром TEE.
- **Прямой аудит кода доверия и криптографии:**
  - Проверка реестра TEE: [`crates/primerouter-trust/src/tee_registry.rs`](crates/primerouter-trust/src/tee_registry.rs)
  - Аттестация AMD SEV-SNP: [`crates/primerouter-trust/src/attestation.rs`](crates/primerouter-trust/src/attestation.rs)
  - Транспорт Noise E2EE: [`crates/primerouter-trust/src/crypto.rs`](crates/primerouter-trust/src/crypto.rs)
  - Подписанные квитанции: [`crates/primerouter-trust/src/receipt.rs`](crates/primerouter-trust/src/receipt.rs)
- **Проверка установщиков клиентов:** сверьте размер и SHA-256 пакета с `<package>.artifact.json` и проверьте подпись Ed25519 ключом [`resources/client-release-signing-public.b64`](resources/client-release-signing-public.b64) (реализация в [`crates/primerouter-update/src/lib.rs`](crates/primerouter-update/src/lib.rs)).

## Структура репозитория

| Каталог | Содержимое |
| --- | --- |
| [`apps/`](apps/) | **User Client**, **Partner Client**, **User/Partner Desktop** (Tauri v2) и **Attested Worker** (включая упаковку AMD SEV-SNP appliance) |
| [`crates/`](crates/) | Общие крейты **Core** (`primerouter-core`, `primerouter-trust`, `primerouter-transport`, `primerouter-public-api`, `primerouter-compat-runtime`), **Contracts** (`primerouter-compat-contract`, `primerouter-proto`, `primerouter-error-contract`, `primerouter-error-derive`) и **Clients** (`primerouter-agent-context`, `primerouter-desktop-shell`, `primerouter-maintenance`, `primerouter-operations`, `primerouter-update`) |
| [`proto/`](proto/) | Версионированные схемы Protobuf для взаимодействия Relay и Worker |
| [`vendor/`](vendor/) | Патчи сторонних транспортных библиотек (`btls-sys`, `hyper`) |
| [`deploy/`](deploy/) | Шаблоны Docker Compose для клиентов и примеры конфигурации телеметрии/выпуска Worker |
| [`resources/`](resources/) | Встроенный открытый ключ Ed25519 для проверки релизов клиентов |
| [`scripts/`](scripts/) | Скрипты упаковки клиентов, сборки Docker-образа Worker и генерации Protobuf |
| [`docs/`](docs/) | [Руководство по архитектуре и аудиту безопасности](docs/ARCHITECTURE.md) и [Воспроизводимая сборка Worker](docs/BUILDING-WORKER.ru.md) |

## Сборка из исходного кода

**Требования:** Rust 1.95 (Edition 2024) с целью `wasm32-unknown-unknown` (`rustup target add wasm32-unknown-unknown`), Node.js 22 с `npm`, Git, компилятор C/C++, `cmake`, `clang`/`libclang` и заголовочные файлы OpenSSL. Для настольных установщиков также нужны [зависимости Tauri v2](https://v2.tauri.app/start/prerequisites/) и `tauri-cli` v2.

### Проверка компиляции

```sh
# Полное рабочее пространство вместе с настольными приложениями Tauri (macOS или Linux с GTK/WebKitGTK)
cargo check --locked --workspace --all-targets
```

<details>
<summary>Проверка без GUI-зависимостей (CLI-клиенты, Worker и общие крейты)</summary>

```sh
cargo check --locked \
  -p primerouter-compat-contract -p primerouter-error-contract -p primerouter-error-derive -p primerouter-proto \
  -p primerouter-compat-runtime -p primerouter-core -p primerouter-public-api -p primerouter-transport -p primerouter-trust \
  -p primerouter-agent-context -p primerouter-maintenance -p primerouter-operations -p primerouter-update \
  -p primerouter-user-client -p primerouter-partner-client \
  -p primerouter-attested-worker --all-targets
```

</details>

### Сборка автономных клиентов

```sh
rustup target add wasm32-unknown-unknown
npm ci --prefix apps/primerouter-user-client/web && npm run build --prefix apps/primerouter-user-client/web
npm ci --prefix apps/primerouter-partner-client/web && npm run build --prefix apps/primerouter-partner-client/web
cargo build --locked --profile client-release -p primerouter-user-client -p primerouter-partner-client
```

Бинарные файлы создаются в `target/client-release/` (`.exe` на Windows). Для настольных пакетов выполните `cargo install --locked tauri-cli --version '^2'`, а затем `cargo tauri build -- --profile client-release` в `apps/primerouter-user-desktop/` или `apps/primerouter-partner-desktop/`.

### Проверка генерации Protobuf

```sh
cargo install --locked protoc-gen-prost@0.4.0 protoc-gen-tonic@0.4.0
bash scripts/generate-rust-proto.sh
git diff --exit-code -- crates/primerouter-proto/src/generated/
```

Инструкция по воспроизводимой сборке Worker UKI (Linux/amd64) и проверке измерения AMD SEV-SNP приведена в [docs/BUILDING-WORKER.ru.md](docs/BUILDING-WORKER.ru.md).

## Лицензия и безопасность

- Лицензия [Apache-2.0](LICENSE). Сторонние библиотеки в [`vendor/`](vendor/) сохраняют свои лицензии.
- Модель угроз, инструкции по проверке и приватная отправка уязвимостей: [SECURITY.md](SECURITY.md).
- Руководство для контрибьюторов: [CONTRIBUTING.md](CONTRIBUTING.md).
