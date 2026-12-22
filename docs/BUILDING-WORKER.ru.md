# Воспроизводимая сборка Worker

[English](BUILDING-WORKER.md) · [简体中文](BUILDING-WORKER.zh-CN.md) · [Русский](BUILDING-WORKER.ru.md) · [Обзор](../README.ru.md)

Один и тот же commit исходного кода и полный набор входных данных должны давать идентичный исполняемый файл Worker и Unified Kernel Image (UKI). Официальные релизы компилируются **один раз**, используют существующий кеш Cargo и измеряют фактический итоговый образ. Независимая пересборка относится к проверке; обязательной повторной компиляции и дополнительного барьера подписи нет.

Чтобы проверить опубликованный выпуск Worker, пересоберите его по точному commit исходного кода, образам сборщиков, входным файлам ядра и рецепту упаковки именно этого выпуска. Затем сравните хеши Worker ELF, initrd и UKI EFI с записями выпуска и сверьте пересчитанное измерение AMD SEV-SNP с аутентифицированным реестром TEE. Всегда используйте рецепт проверяемого выпуска: изменения инструментария, переназначения путей или схемы сборки дают другие байты на выходе.

## Фиксированные входные данные

| Вход | Необходимая идентичность |
| --- | --- |
| Исходники | Полный commit репозитория и SHA-256 файла `Cargo.lock` |
| Сборщик Rust | ID итогового образа `linux/amd64` и доступ к точным байтам образа с компилятором, компоновщиком и нативными библиотеками (справочное определение: [Dockerfile](../apps/primerouter-attested-worker/snp-appliance/Dockerfile)) |
| Компиляция | Профиль release, стандартные feature и `transport-fingerprint`, фиксированные пути исходников/Cargo и флаги переназначения путей |
| Сборщик UKI | Итоговый образ, модули ядра, неизменяемая ОС с манифестом источника, сертификаты CA, библиотеки, EFI stub, `cpio`/`gzip`/`ukify` |
| Ядро | Точные байты, SHA-256 и соответствующая версия |
| Измерение | Точные OVMF, скрипт и пакет измерения, тип CPU, число vCPU, режим QEMU и `guest-features 0x1` |
| Эталон | Хеш UKI из доверенного релиза, измерение из реестра и хеши ELF/initrd из соответствующих записей выпуска |

Digest базового образа сам по себе не закрепляет пакеты, установленные позже через `apt`. Используйте итоговый образ сборщика, зафиксированный для выбранного выпуска, и сохраняйте его точные байты доступными для независимой проверки.

## Одна компиляция

Понадобятся Git, POSIX-хост с Python 3 и Docker с поддержкой `linux/amd64`. Переключитесь на выбранный commit выпуска, поместите входные данные в `target/release-inputs/` и выполните из корня репозитория:

```sh
WORKER_RUST_BUILDER='sha256:<final-rust-builder-id>'
WORKER_UKI_BUILDER='sha256:<final-uki-builder-id>'
WORKER_KERNEL_VERSION='<release-kernel-version>'

DOCKER_EXISTING_BUILDER_ID="$WORKER_RUST_BUILDER" \
KERNEL_IMAGE="$PWD/target/release-inputs/kernel" \
OUTPUT_DIR="$PWD/target/rebuild/appliance" \
SOURCE_DATE_EPOCH=0 \
bash scripts/build-primerouter-snp-attested-worker-appliance-docker.sh
```

[Обёртка Docker](../scripts/build-primerouter-snp-attested-worker-appliance-docker.sh) повторно использует кеш внутри текущего checkout. Cargo запускается с `--locked`; локаль, часовой пояс, epoch и переназначение путей фиксируются, обёртки компилятора отключены, а стандартные feature release сохранены. Фиксированные пути в контейнере: `/workspace/primerouter`, `/build-cache/cargo-home` и `/build-cache/target`.

## Одна сборка UKI

Выбранный образ сборщика UKI уже должен содержать соответствующие модули ядра, `/opt/primerouter/os-source` и соседний файл `os-source-manifest.json`. Dockerfile сборщика Rust эту среду не создаёт.

```sh
docker run --rm --pull=never --platform linux/amd64 --network none \
  --mount "type=bind,source=$PWD,target=/source/primerouter,readonly" \
  --mount "type=bind,source=$PWD/target/rebuild/appliance,target=/appliance,readonly" \
  --mount "type=bind,source=$PWD/target/release-inputs,target=/kernel,readonly" \
  --mount "type=bind,source=$PWD/target/rebuild,target=/output" \
  "$WORKER_UKI_BUILDER" python3 \
  /source/primerouter/apps/primerouter-attested-worker/snp-appliance/build-uki.py \
  --worker-binary /appliance/root/usr/local/bin/primerouter-attested-worker \
  --kernel /kernel/kernel --kernel-version "$WORKER_KERNEL_VERSION" \
  --os-root /opt/primerouter/os-source --output /output/uki-build
```

[Сборщик UKI](../apps/primerouter-attested-worker/snp-appliance/build-uki.py) сортирует пути архива, фиксирует метки времени и владельца, нормализует права исполняемого файла Worker, использует `cpio --reproducible`, `gzip -n -6` и `ukify` с `SOURCE_DATE_EPOCH=0`. Измеряемая командная строка ядра определена в этом скрипте. Для упаковки используйте новый выходной каталог; обычная компиляция сохраняет свой кеш.

Результаты в `target/rebuild/uki-build/`: `worker.initrd.cpio.gz`, `primerouter-worker.efi` и `manifest.json`. Скрипт appliance создаёт initramfs, а не итоговый образ EFI. Выпуски, собранные по схеме с неизменяемым runtime, должны воспроизводиться по той же схеме и с точным базовым UKI; результаты разных рецептов не взаимозаменяемы.

## Независимая проверка

Сравните пересобранные артефакты с независимо проверенными записями выпуска:

```sh
shasum -a 256 \
  target/rebuild/appliance/root/usr/local/bin/primerouter-attested-worker \
  target/rebuild/uki-build/worker.initrd.cpio.gz \
  target/rebuild/uki-build/primerouter-worker.efi
```

Манифест содержит `initrdSha256`, `ukiSha256` и хеш ELF в `files["usr/local/bin/primerouter-attested-worker"]`. Внутренняя согласованность локального манифеста сама по себе не доказывает совпадения с официальным выпуском.

Поместите скрипт измерения выпуска и соседний пакет `sevsnpmeasure/` в `target/release-inputs/` вместе с требуемым окружением Python и вычислите измерение запуска AMD SEV-SNP:

```sh
python3 target/release-inputs/sev-snp-measure.py --mode snp \
  --vcpu-type '<release-cpu-type>' --vcpus '<release-vcpu-count>' \
  --vmm-type QEMU --guest-features 0x1 \
  --ovmf target/release-inputs/ovmf.fd \
  --kernel target/rebuild/uki-build/primerouter-worker.efi
```

Результат должен совпасть с измерением в аутентифицированном реестре TEE. Сравнивайте фактические хеши и измерение; при любых расхождениях проверяйте исходники, образы сборщиков, зависимости, пути, метаданные файлов и параметры ВМ. Одного успешного завершения сборки недостаточно.

Проверка подтверждает, что опубликованные входные данные воспроизводят измеренный артефакт выпуска; она не требует собирать каждый последующий выпуск дважды. При изменении инструментария или упаковки требуется повторная проверка. Закрытые ключи подписи для пересборки и сравнения не нужны, а рабочие секреты никогда не входят в публичные входные данные сборки.
