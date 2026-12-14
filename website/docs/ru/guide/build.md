# Сборка из исходников

Понадобятся Rust 1.100.1 или совместимая более новая версия, Cargo, современный Git и системные зависимости GPUI.

~~~bash
git clone https://github.com/forby-dev/forby.git
cd forby
cargo build --locked --release --bin forby
~~~

Исполняемый файл сам по себе не является полноценным дистрибутивом: необходим комплектный Xray Core и геоданные рядом с приложением (каталог xray/ или ресурсы приложения macOS).

См. [скрипты упаковки](https://github.com/forby-dev/forby/tree/main/packaging) и [workflow релиза](https://github.com/forby-dev/forby/blob/main/.github/workflows/release.yml).

## Документация

~~~bash
cd website
npm install
npm run dev
~~~
