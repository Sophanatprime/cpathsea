# kpathsea 与 cpathsea 接口对照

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
