# cpathsea 公开接口速查

For choosing the right builder, configuration source, and installation
discovery mode, see [BUILDER.md](BUILDER.md).

运行 `cargo doc -p cpathsea --no-deps --open` 查看完整 Rustdoc。下面的 `tex` 是一个 `CPathSea` 实例。优先使用实例方法；同名自由函数仍可用，但 `tex.cnf_get(key)` 返回借用的 `Option<&str>`，`cnf_get(&tex, key)` 返回拥有所有权的 `Option<String>`。

## 查配置、取变量，还是生成搜索路径？

假设程序名为 `latex`，配置有 `TEXINPUTS = base` 和 `TEXINPUTS.latex = $ROOT/{a,b}//`，实例覆盖 `ROOT=tree`、`TEXINPUTS=before;;after`：

| 调用 | 结果 | 用途 |
| --- | --- | --- |
| `tex.cnf_hash().get("TEXINPUTS")` | `base` | 按字面键读合并配置，不尝试程序后缀 |
| `tex.cnf_get("TEXINPUTS")` | `$ROOT/{a,b}//` | 优先读程序专属配置，忽略环境覆盖，不展开 |
| `tex.var_value("TEXINPUTS")` | `before;;after` | 按裸键取有效值，展开变量和开头的 `~`，不填默认路径 |
| `tex.var_expand("$ROOT/{a,b}//")` | `tree/{a,b}//` | 替换任意文本里的变量引用，不展开花括号 |
| `tex.init_format_return_varlist(FileFormat::TeX)` | `TEXINPUTS` | 只取候选变量名，不取值 |
| `tex.init_format(FileFormat::TeX)` | `before;tree/a//;tree/b//;after` | 合并默认路径、配置与覆盖，再展开搜索列表 |
| `tex.format_paths(FileFormat::TeX)` | 依次借用上面的四个元素 | 不分配路径数组，也不枚举磁盘目录 |

`var_value("KEY")` 依次检查实例变量中的 `KEY.latex`、`KEY_latex`、`KEY`，再查配置。`var_expand("$KEY")` 从 `KEY_latex` 开始，不尝试点号形式的实例变量。未定义时，裸键查询返回 `None`，文本中的 `$KEY` 原样保留，`${KEY}` 替换为空串。

## 选择展开阶段

| 方法 | 作用 |
| --- | --- |
| `default_expand(path, fallback)` | 只填一个空位，优先级为开头、结尾、首个双分隔符；不是全量展开 |
| `tilde_expand(name)` | 只处理开头或 `!!` 后的 `~`；不查其他用户的主目录 |
| `expand(name)` | 对单个名字先替换变量，再处理开头的 `~` |
| `brace_expand(path)` | 展开变量、嵌套花括号和各项的 `~`，最后应用 `KPSE_DOT`；保留 `!!`、`//` 和不存在的目录 |
| `element_dirs(element)` | 惰性枚举一个已展开元素对应的真实目录；不要传列表或 `!!` 前缀 |
| `path_expand(path)` | 在花括号展开后去掉 `!!`、遍历 `//`，只返回现存目录；适合展示，不适合作为数据库限定搜索的输入 |
| `cpathsea::path_list_matches(target, patterns)` | 纯路径判断，匹配目标本身或直接父目录；支持嵌套花括号和 `//`，不需要实例、不访问磁盘、不展开变量和 `~` |

**按格式查找**用 `find_path` / `find_paths`，自动选择搜索列表和后缀，并在 Windows 尝试还原磁盘实际拼写。若路径只交给 `File::open` 等 OS API、不需要还原大小写或长文件名，用 `find_raw_path` / `find_raw_paths`；格式、顺序和迭代器惰性不变。`open_file` 内部也用此快速入口。**自定义列表**用 `path_search` / `all_path_search`，传入 `brace_expand` 的结果，不自动追加后缀。需要多个候选名时用 `path_search_list`。`find_file` / `find_file_generic` 是 UTF-8 输出版本。

`tex.path_db().iter()` 按数据库顺序返回 `EntryRef`，包括目录和重复记录。`directory()` 是父目录，`basename()` 是文件或目录的原名，`is_dir()` 根据 `ls-R` 中是否有对应完整路径的目录标题判断。首次调用 `path_db()` 可能加载索引，之后迭代不访问磁盘。只取文件名时不读取父目录：

```rust
use cpathsea::db::EntryRef;

let names = tex.path_db().iter().filter_map(EntryRef::file_basename);
```

启用 `parallel` 特性并导入 `rayon::prelude::*` 后，可将 `iter()` 换成 `par_iter()`，不受查找并行开关影响。它返回 `IndexedParallelIterator`，需要原始记录序号时，在过滤前调用 `enumerate()`。收集到 `Vec` 时顺序与串行一致；`for_each` 的回调顺序不保证。

## 配置来源与文件名检查

- `tex_live(root)` 选安装根目录；`first_cnf_file(file)` 必读首文件，再跟随一次 `TEXMFCNF`；`config_file(file)` 只读显式列表。`standalone()` 不继承环境覆盖，也不妨碍以上显式配置。
- `search_root(dir)` 提供数据库和递归搜索的后备根，不等价于选择 TeX Live 安装。`init_format(FileFormat::Db)` 是候选路径；`db_dir_list()` 是实际加载了非空索引的根目录。
- `set_variable` 设置一个实例键；`apply_cnf_line` 解析一条配置赋值，同时设置普通键和程序限定键。两者都不改原始配置或进程环境。
- 导入 `use cpathsea::FileSecurity;` 后，调用 `tex.in_name_ok(name)` 或 `tex.out_name_ok(name)` 检查文件名。`open_file()` 不会自动执行这些检查。

## kpathsea 与 cpathsea 接口对照

依据本地 `kpathsea/*.h` 和 TeX Live 2026 Windows DLL 的 `kpathsea_*` 导出。下表省略 C 前缀；说明功能入口，不表示 C ABI 或每个边界条件均已验证。未标模块的实例方法位于 `CPathSea`。

| C 接口 | Rust 入口及差异 |
| --- | --- |
| `new`, `finish`, `set_program_name`, `reset_program_name` | `new`、`new_with_program`、`builder().program(...)`、`reset_program_name`；析构由 Rust 管理。 |
| 显式首文件（Rust 扩展） | `CPathSea::from_first_cnf_file(path)` 或 `Builder::first_cnf_file(path)`；先读指定文件，再按其 `TEXMFCNF` 加载，`config_files()` 返回实际顺序。 |
| `init_prog` | `init_prog` 设置前缀、DPI、模式、回退字体和分辨率，不开启自动生成。 |
| `xputenv`, `xputenv_int` | `Builder::variable`、`set_variable` 只改本实例，不改进程环境。 |
| `cnf_get`, `cnf_line_env_progname` | `cnf_get`、`cnf_line_env_program_name`；另可用 `config_files`、`cnf_hash`。 |
| `var_expand`, `var_value`, `brace_expand`, `path_expand` | 同名函数，另有 `expand`、`default_expand`、`tilde_expand`。 |
| `absolute_p`, `readable_file`, `dir_p` | `is_absolute_p`、`readable_file`、`Path::is_dir`。可读性检查使用 Rust 文件打开结果，不移植 C 的路径截断逻辑。 |
| `path_search`, `all_path_search` | `path_search`、`all_path_search`；传入已展开的搜索路径。内部列表搜索也公开为 `path_search_list`。 |
| `init_format`, `init_format_return_varlist`, `set_suffixes` | `init_format`、`init_format_return_varlist`、`set_suffixes`；`format_paths` 遍历路径元素，`suffixes` 遍历主或备用后缀。 |
| `find_file`, `find_file_generic`, `open_file` | `find_path`、`find_paths` 返回原生路径；字符串接口 `find_file`、`find_file_generic`。`open_file` 返回 `io::Result<File>`，不退出进程，不自动调用策略检查。 |
| `in_name_ok`, `out_name_ok` 及 `silent`、`extended` 组合 | `FileSecurity` trait 与同名实例方法。非静默拒绝用 `log` 报告。`security::kpsewhich_name_ok` 单独适配实测 CLI 策略。 |
| `find_glyph`, `bitmap_tolerance`, `magstep_fix` | `find_glyph`、`find_pk`、`find_gf`、`bitmap_tolerance`、`magstep_fix`。后者只返回校正 DPI，未提供 C 的 `m_ret` 输出。 |
| `tex_hush` | `tex_hush` 读取 `TEX_HUSH`。 |

未对等移植：`dir_links` 的链接数缓存，`init_user_info`、`getpwnam` 等账户查询（当前 `~user` 仍使用当前用户目录），Windows 旧代码页、日文字节判断、长路径转换、stdio 和进程包装，以及上游版本和错误报告地址符号。按项目约定不提供 `make_tex`、`maketex_option`、`set_program_enabled` 的工具调用、`getopt` 或 C ABI。测试中的 CLI 对照不替代逐个库接口的差分验证。
