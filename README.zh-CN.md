# cpathsea（中文）

English README: [README.md](README.md). Builder and configuration details:
[BUILDER.md](BUILDER.md).

参照 kpathsea 重写的 Rust 文件查找库，采用 LGPL-2.1-or-later。不调用字体生成工具。`cpsewhich` 是基于该库的独立命令行工具。

`cargo build --locked --release` 默认构建根目录的库和 `cpsewhich/` 下的命令行工具。`kpse-compare/` 是单独的 Windows x64 对照工具。正常构建和测试不需要本地 kpathsea 源码、TeX Live 安装或大型索引。

```rust
use cpathsea::{CPathSea, FileFormat};

fn main() -> std::io::Result<()> {
    let tex = CPathSea::builder().program("kpsewhich").build()?;
    let first = tex.find_path("plain.tex", FileFormat::TeX, true);
    let fonts = CPathSea::builder()
        .standalone()
        .search_root("./fonts")
        .parallel(true)
        .build()?;
    for path in fonts.find_paths("Example", FileFormat::Woff, true, true) {
        println!("{}", path.display());
    }
    Ok(())
}
```

- 用 `tex_live(root)` 指定安装根目录，或按优先级多次调用 `config_file(path)`。未指定时根据环境变量和 `PATH` 中的安装布局发现配置，不执行外部程序。`standalone()` 关闭自动发现与环境覆盖，`variable(name, value)` 设置实例变量。`search_root` 提供无格式配置时的递归搜索根目录。
- `build()` 报告配置读取错误。`texmf.cnf`、`ls-R`、`aliases` 和 `texfonts.map` 使用 UTF-8；损坏的索引文件整体跳过，不影响被查找文件本身的二进制内容。
- `find_paths(name, format, must_exist, all)` 返回 `PathBuf` 迭代器。`must_exist` 允许数据库未命中时再查磁盘，但不覆盖 `!!`。`all` 为 `false` 时仅取首项。`find_file` 和 `find_file_generic` 提供字符串形式。可用 `Arc` 共享实例；目录、数据库或映射变化后用 `reset_search(&mut self)` 清空搜索缓存。修改配置文件后重新构造实例。
- 默认编入 `parallel`，需显式调用 `parallel(true)` 才并行构建大型 `ls-R` 索引。按目录边界拆块并按文件名分片，仍保留文件中的原始顺序。小索引、单线程池或关闭编译特性时串行建库。无论是否启用并行，同一实例均可安全地并发查询。库不做 Unicode 规范化，不主动将全角 `Ａ` 和半角 `A` 视为同名。大小写查找规则不变。

## 独立部署与配置选择

`resolve_tex_environment()` 先在当前可执行文件的同一目录查找 `kpsewhich` 或 `tex`（Windows 下为 `.exe`）。找到任一个且能定位受支持的 `texmf.cnf` 布局，就直接选择该安装；否则按 `PATH` 目录顺序做相同检查。前一个目录只有 `tex` 时也优先于后一个目录的 `kpsewhich`。整个过程不会启动这些程序，没有可识别的安装时返回 `None`。

```rust
if let Some(builder) = cpathsea::resolve_tex_environment() {
    let tex = builder.program("xelatex").build()?;
    let article = tex.find_path("article.cls", cpathsea::FileFormat::TeX, true);
}
```

返回的 `Builder` 不继承进程变量覆盖。只按受支持的 `texmf.cnf` 布局识别，跳过相对 `PATH` 项、只有可执行文件的目录和仅使用原生 FNDB 的 MiKTeX 安装，不回退到递归扫描。配置内容由 `build()` 读取，读取失败时返回错误。

`cpsewhich` 不必安装在 TDS 中。可直接指定首个配置文件，无需设置环境变量：

```powershell
cpsewhich --first-cnf-file 'B:\texlive\2026\texmf.cnf' plain.tex
cpsewhich --first-cnf-file './settings/texmf.cnf' --show-path=cnf
```

```rust
use cpathsea::CPathSea;

fn main() -> std::io::Result<()> {
    let tex = CPathSea::builder()
        .standalone()
        .program("latex")
        .first_cnf_file("./settings/texmf.cnf")
        .build()?;
    for file in tex.config_files() {
        println!("{}", file.display());
    }
    Ok(())
}
```

- 首文件必须可读且为 UTF-8，否则直接报错。首文件中的 `TEXMFCNF`（含程序限定形式）展开后决定第二阶段加载哪些 `texmf.cnf`。例如 `TEXMFCNF = {local,dist}/web2c` 会依次读取首文件所在目录下的 `local/web2c/texmf.cnf` 和 `dist/web2c/texmf.cnf`。只展开一轮配置列表，同一文件只读一次，同名键以先读者为准。
- 没有 `TEXMFCNF` 时，按显式 `tex_live`、首文件中的 `TEXMFROOT` 或首文件所在的标准安装树查找默认配置；没有可用根时只读首文件。相对 `TEXMFROOT` 和相对的配置搜索目录以首文件所在目录为基准，不改变进程工作目录。
- 显式首文件绕过继承的 `TEXMFCNF`、`TEXMFROOT` 和 `PATH` 安装选择。等价的库快捷入口是 `CPathSea::from_first_cnf_file(path)`。普通变量仍有环境覆盖；库调用加 `standalone()` 可禁用继承。`config_file()` 指定固定列表，不跟随其中的 `TEXMFCNF`，不能和 `first_cnf_file()` 混用。

未指定首文件时，保留按安装位置和环境发现配置的策略。以下是两种独立的 PowerShell 用法：

```powershell
Remove-Item Env:TEXMFCNF -ErrorAction SilentlyContinue
$env:TEXMFROOT = 'B:\texlive\2026'
cpsewhich --all texmf.cnf
cpsewhich plain.tex
```

```powershell
Remove-Item Env:TEXMFROOT -ErrorAction SilentlyContinue
$env:TEXMFCNF = 'D:\settings\web2c'
cpsewhich --show-path=tex
```

- `TEXMFCNF` 接受目录列表，也可直接指向 `texmf.cnf`。目录列表中排在前面的配置优先。首尾或连续分隔符可插入默认搜索路径。未要求插入默认路径时，不会因指定目录缺文件而读取另一套安装的配置。`--cnf-line` 在加载后覆盖变量，不能选择启动配置。
- `TEXMFROOT` 指定安装根和 `SELFAUTO*` 的推导基准；两者同时存在时，`TEXMFCNF` 仍决定读取哪些文件。未指定根时，可从标准的 `texmf-dist/web2c` 等目录反推安装根。独立配置若不属于 TeX Live 树，应自行定义其需要的根变量和搜索路径。
- 两者均未指定时，先检查当前程序所在的安装树或程序旁的 `texmf.cnf`，然后按与 `resolve_tex_environment()` 相同的规则查找 `PATH`。不会因为工作目录里恰好有 `texmf.cnf` 就加载它。没有配置时仍可用 `--path`、格式环境变量或当前目录；`KPATHSEA_WARNING=0` 关闭缺少配置的提示。
- 库调用可用 `config_files()` 查看实际加载的文件。显式 `config_file` 选定文件，`tex_live` 选定根；要隔离进程中已有的环境变量，使用 `CPathSea::builder().standalone().tex_live(root).build()`。

## 查找与公开接口

`find_path`、`path_search` 返回 `Option<PathBuf>`。`find_paths`、`all_path_search`、`path_search_list` 按需返回路径；首次 `next()` 才开始查找。单次查询始终按路径顺序执行，只取首项时命中后不再访问后续目录。索引首次使用时仍需构建，全部结果的去重也需要记住已返回的键。`path_search_list` 按 C 的规则优先检查绝对和显式相对候选，因此传入的候选迭代器须可克隆并可重复遍历。

参见 [C 与 Rust 的公开接口对照](API.md)。

## cpsewhich

```text
cargo build --release --bin cpsewhich
cargo run --release --bin cpsewhich -- --help
cpsewhich --all --subdir=base article.cls
cpsewhich --no-parallel --all color.sty
cpsewhich --progname=latex --show-path=tex
cpsewhich --engine=pdftex --format=fmt pdflatex.fmt
cpsewhich --path=./tex// --must-exist example.tex
cpsewhich --help-formats
```

`clap` 只在二进制包中使用。支持 `--option=value`、`--option value`，并兼容 `-option=value`。默认按 `kpsewhich` 程序名展开配置。多版本环境可设置 `TEXMFROOT` 或将目标安装的二进制目录放在 `PATH` 首位。`--interactive` 在处理初始查询后继续读取标准输入，用 `q`、`quit` 或 EOF 结束。退出码为未找到的文件、未定义变量和未通过检查的文件名的数量，超过 255 时为 1。

`cpsewhich` 默认并行构建大型 `ls-R` 索引，使用其独有选项 `--no-parallel` 可改为串行建库。两种模式都按相同顺序查找和输出。Rust 库仍默认串行建库。

与 TeX Live 2026 一致，`--safe-in-name` 和 `--safe-extended-in-name` 仅检查参数非空，不以 `openin_any` 限制读取，不能用作访问控制。

`--mktex` 保留磁盘回退并给出警告，不启动外部生成工具；`--no-mktex` 关闭该回退。`--debug` 接收数字位掩码，诊断写入标准错误。`--version` 显示实际的 `cpsewhich` 版本。`--help-formats` 还列出 WOFF。

运行 CLI 集成测试：`cargo test -p cpsewhich`。这些测试自建临时文件树，不需要安装 TeX Live。与真实 `kpsewhich` 的对照统一在 `kpse-compare --cli` 中运行。

## 位图字体

用 `find_glyph("cmr10", 600, FileFormat::AnyGlyph)` 查找已有位图；指定单一格式时可用 `find_pk("cmr10", 600)` 或 `find_gf("cmr10", 600)`。传入不带后缀的字体名。返回的 `GlyphFile` 包含实际路径、字体名、DPI、格式和来源。普通 `find_file` 不推断 DPI。

先查指定 DPI，再按从低到高的顺序尝试容差范围内的其他 DPI。每个 DPI 先 PK 后 GF；每种格式依次尝试 `cmr10.600pk`、`dpi600/cmr10.pk`，Windows 还尝试 `600/cmr10.pk`。未命中再查字体映射、回退分辨率和备用字体。可用 `bitmap_mode`、`fallback_resolutions`、`fallback_font` 配置，不调用生成工具。

## 验证

`cargo test --locked --workspace` 运行工作区测试。小型索引和别名样本在 `tests/fixtures/`。库和命令行工具声明的最低 Rust 版本为 1.85，开发依赖 Criterion 0.8.2 要求运行测试和基准时使用 Rust 1.86 或更高版本。

Windows 上的 `cpsewhich`、`basic` 示例及 `lookup`、`large` 基准使用 `mimalloc`。`cpathsea` 库本身不设置全局分配器，嵌入其他程序时由宿主选择。文件索引和目录表使用非密码学哈希 `foldhash`，查找顺序不依赖哈希表的迭代顺序。

基础查找基准 `lookup` 直接调用 `resolve_tex_environment()`，优先检查基准程序所在目录，再按 `PATH` 顺序选择 TeX 安装。未找到兼容安装时跳过。基准只调用 Rust API，不启动其他程序或加载 TeX 动态库。环境发现不计入耗时。

```powershell
cargo bench --bench lookup -- --noplot --save-baseline before-opt
# 修改代码后在相同环境复测
cargo bench --bench lookup -- --noplot --baseline before-opt
```

`find_path/distinct` 每轮新建实例并预载 `ls-R`，计时区间内依次查询 16 个不同文件，每个文件只查一次，包含首次格式初始化和目录展开。耗时为整批时间，吞吐量按文件数计算。可用 `cargo bench --bench lookup -- distinct --noplot` 单独运行。

`lookup/serial`、`lookup/parallel` 区分串行建库和并行建库，单次请求内部均按顺序查找。`cargo bench --bench lookup -- independent --noplot` 则在同一预热实例上对比调用方串行和用 Rayon 并行查找 1、4、16、64、256 个不同文件，按输入顺序核对结果，不包含索引加载。两种并行互不依赖。

`cold` 分开测构建实例、已构建实例首次加载索引、已构建实例首次查找 `plain.tex`（包含按需加载索引），不清空操作系统缓存。其他单项微基准使用已预热的实例重复测首项、补后缀、未命中、`must_exist` 重试、全部结果和显式路径查找。全量查询逐项消费，不收集成数组。未编入 `parallel` 时只测串行。运行前需确保安装中包含样本文件及至少两个 `color.sty` 命中。

磁盘查找会复用同一实例中已完整遍历的 `//` 目录列表（包括空列表），提前停止不会留下不完整的列表。增删子目录后调用 `reset_search()` 刷新。文件命中、未命中及 Windows 长文件名还原结果均不缓存。

Windows 下，格式查找对至少四层的盘符绝对路径使用 `GetFinalPathNameByHandleW` 验证拼写。索引命中时尽量复用检查文件类型的句柄，先按原路径去重，再验证拼写。仅当盘符大小写、分隔符以外的所有字符均相同时复用输入，不会把解析后的链接目标当作查找结果。验证失败、拼写不符、相对路径和 UNC 路径均沿用逐级 `FindFirstFileW`。`cargo bench --bench windows_path -- --noplot` 使用六个不同的 TeX 文件，分别以原始和全大写路径为输入，先比较两种实现返回的原始路径，再单独测量整批还原耗时。

大型索引不随仓库分发。要运行大索引基准，可将完整 TeX Live 2026 安装的 `texmf-dist/ls-R` 复制到 `tests/ls-R-large`；缺少该文件时会跳过此基准。

`cargo bench --bench large -- --noplot` 使用 `tests/ls-R-large` 的完整副本，分别测量串行和并行建索引、单路径查询和 128 个路径元素的查询。临时目录仅创建 4 个命中文件，不复制完整 TeX 树。路径使用 `!!`，长路径的前 127 项不匹配，最后一项命中。热查询测首个命中、未命中和全部 3 个命中，计时前校验全部索引记录、路径及顺序。建索引时间不包含样本复制与索引析构，不清空系统文件缓存。

```text
cargo test --lib --test search
cargo test --lib --test search --no-default-features
```

真实安装的差分及计时测试默认忽略。将 `CPATHSEA_TEST_TEXLIVE` 设为完整 TeX Live 安装的根目录，路径仅供测试使用：

```powershell
$env:CPATHSEA_TEST_TEXLIVE = 'B:\texlive\2026'
cargo test --release --test search -- --ignored --nocapture --test-threads=1
```

```sh
CPATHSEA_TEST_TEXLIVE=/usr/local/texlive cargo test --release --test search -- --ignored --nocapture --test-threads=1
```

库级对照只启动指定安装的 `kpsewhich`，不直接加载动态库。Windows 使用 `bin/windows/kpsewhich.exe`，Unix 使用 `bin/<平台>/kpsewhich`；若存在多个候选平台目录则报错，不按目录枚举顺序猜测。对照覆盖展开、各格式的搜索路径、有序查询和已有位图字体。库的路径列表使用 `;`，对照时将 Unix 参考程序的列表分隔符 `:` 转为 `;`。计时测试只测 Rust 侧，不做跨机器性能断言。

## 直接对比 Rust 库与 TeX Live DLL

`kpse-compare` 是独立的测试包，不参与默认构建。只有 Windows x64 支持默认模式及 `--ls-r`，两者使用 `libloading` 加载指定安装的 `kpathsealibw64.dll`，不运行 `kpsewhich.exe`。只使用可信的、采用 MSVCR100 分配器的 TeX Live x64 安装（本机已验证 2025、2026），安装路径须为 ASCII。`kpsewhich.exe` 的路径用作 DLL 初始化时的 `argv[0]`。设置 `CPATHSEA_TEST_TEXLIVE` 后，可用 `cargo test --release -p kpse-compare -- --include-ignored` 运行 DLL 集成测试。

```powershell
cargo run --release -p kpse-compare -- --root B:\texlive\2026
cargo run --release -p kpse-compare -- --root B:\texlive\2026 --db-only
cargo run --release -p kpse-compare -- --root B:\texlive\2026 --parallel --rounds 5 --iterations 100
```

每个实现只初始化一次，单列初始化加首次查询耗时（不含 DLL 加载，未清空 OS 缓存）。热查找先检查 TeX、数据库路径和逐项结果顺序，再交替计时；每轮总耗时除以调用次数，报告各轮中位数，单位为微秒。`Rust/DLL` 小于 1 表示 Rust 用时较短。两侧均使用 `must_exist=false`，消费全部返回值并释放，不计终端输出。`--db-only` 将 `TEXINPUTS` 限定为 `!!$TEXMFDIST/tex//`，排除递归磁盘回退，但仍会检查索引命中文件是否存在。测试不对速度设通过阈值。

### 逐行对照完整 ls-R

```powershell
cargo run --release -p kpse-compare -- --root B:\texlive\2026 --ls-r tests/ls-R-large --report target/ls-r-2026
```

`--ls-r` 把 UTF-8 索引作为查询清单，不替换安装中的数据库。按原顺序保留每个物理行；注释、空行、目录标题只记录，目录区段中的每个条目（包括子目录名和重复名）都按原名查询，不拼接目录。可加 `--parallel` 开启 Rust 内部并行；不与微基准的 `--iterations`、`--rounds`、`--db-only` 混用。两端在同一进程中各初始化一次，逐条交替先后次序，各自独立查首项和全部结果，不排序、不去重、不折叠大小写。DLL 不导出 `kpsewhich` 的静态格式推断函数，两端共用 Rust 的文件名推断，未知格式按 TeX 查找；WOFF 仅 Rust 支持，DLL 按 TeX 查找。PK/GF 按文件名解析 DPI（默认 600），不生成字体，与 `kpsewhich` 一样忽略位图的 `--all`。

`--report` 默认指向 `target/kpse-compare`，不会覆盖已有报告，复跑请换目录。发现差异时仍处理完整份清单，写完报告后返回非零退出码。运行出错也会返回非零，只有完整的 `summary.json` 表示已处理到文件末尾。

- `rows.jsonl`：行号对应原文件；查询行记录所在目录、名称、两端格式、首项、完整有序路径列表和各次调用耗时（纳秒，含结果收集和 DLL 返回值复制与释放，不含 JSON 写入）。
- `differences.jsonl`：首项或完整列表有任一不同的查询行，每行只记一次。
- `summary.json`：配置路径、物理行分类、总体与分格式的命中和差异计数、四项累计查询耗时及整轮耗时。命中分类以首项为准，双方均未命中也会记录；整轮耗时包括读写，不包括初始化和预热。

### 跨平台对照命令行程序

```powershell
cargo run --release -p kpse-compare -- --root B:\texlive\2026 --cli
cargo run --release -p kpse-compare -- --root B:\texlive\2026 --cli --case index-subdir
```

```sh
cargo build --release -p cpsewhich
cargo run --release -p kpse-compare -- --root /usr/local/texlive --cli --cpsewhich target/release/cpsewhich
```

`--cli` 只启动可执行文件，不加载 DLL。它在 `--root` 下按库级测试的规则定位 `kpsewhich`，将所在目录放在子进程 `PATH` 首位。默认使用同目录的 `cpsewhich`，也可用 `--cpsewhich FILE` 指定本地构建，无需写入安装目录。两端使用相同工作目录、参数、环境覆盖和标准输入。

每个场景每端只启动一次；`--cli` 一次运行所有用例（含边界测试），`--case` 仅用于单独复跑某个用例。每轮只写一份报告，默认放在 `target/cli/run-NNN/`，每次运行自动分配新编号。可用 `--report` 显式指定目录，不会覆盖已有报告。每份报告中，`fixture` 是可检查的微型文件树和完整索引，`cli.jsonl` 保存每组输入、两端退出码、标准输出、诊断、耗时和首个差异。发现差异后继续执行其余场景，最终返回非零。

用例依据 `kpathsea.pdf` 第 5.3、5.6 节及 `kpsewhich.c`。普通输出仅统一 CRLF/LF，保留空行、重复项、大小写和顺序；另核对参考程序的预期退出码，防止双方查找失败也算通过。诊断检查关键内容；帮助、版本按功能检查，`--help-formats` 对照共同格式的名称、后缀、变量与原始路径，单独检查 Rust 的 WOFF 扩展。`--mktex` 与 `--no-mktex` 配对，不调用生成工具。

`index-only` 和 `disk-retry` 使用完整索引、无索引的普通目录和无索引的 `!!` 目录。通过 `--debug=32` 核对首次查找及 `must_exist` 重试阶段，不依赖过期索引。`!!` 禁止文件系统回退；普通目录没有适用索引时直接查磁盘。有适用索引时，只有初次格式查找未命中且启用 `--must-exist` 才允许重试。这里的磁盘查找不包括验证索引命中路径是否存在。参见 `kpathsea.pdf` §5.5.1、§5.6.2。
