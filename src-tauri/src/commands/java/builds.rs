use std::io::Read;
use std::path::{Path, PathBuf};

use crate::commands::walk;
use crate::models::{JavaBuildGroup, JavaBuildTool, JavaCommandAction};

/// 构建文件内容读取上限:spring-boot 标记检测只需读文件头部,超大文件截断防卡顿
const MAX_BUILD_FILE_BYTES: usize = 1024 * 1024;

/// pom.xml 中判定「该模块可用 mvn spring-boot:run 运行」的标记:spring-boot-maven-plugin。
/// 不能用宽泛的 "spring-boot" 字符串:多模块工程里根聚合 pom 与依赖 spring-boot-starter
/// 的库模块都会命中,但它们没有可运行的主类,spring-boot:run 会失败
/// (实测 ruoyi-vue-pro:仅 yudao-server 等入口模块声明该插件)
const POM_MARKER: &str = "spring-boot-maven-plugin";
/// build.gradle(.kts) 中判定 Spring Boot 项目的标记(boot 插件 id)
const GRADLE_MARKER: &str = "org.springframework.boot";

/// spring-boot:run 固定追加参数。fork=false 让应用跑在 Maven 自身 JVM 里,
/// 不再以超长 classpath 拼子进程命令行,规避 Windows 命令行长度上限的
/// 「路径过长」启动失败;useTestClasspath=false 不把测试类路径拼进 classpath。
/// 每段 -D 必须套双引号:PowerShell 会把以 - 开头的裸词从点号处拆开,
/// -Dspring-boot.run.fork=false 会被拆成 -Dspring-boot 与 .run.fork=false,
/// 后者被 Maven 当生命周期阶段报「Unknown lifecycle phase」(cmd/bash 无此问题)
const SPRING_BOOT_RUN_FLAGS: &str =
    "\"-Dspring-boot.run.fork=false\" \"-Dspring-boot.run.useTestClasspath=false\"";

/// 在已遍历的文件清单上提取 Spring Boot 构建分组(供合并扫描复用,避免重复 walk)。
/// 只收录构建文件声明了 spring-boot 运行插件的目录(见各 marker 注释),
/// 普通 Java 项目与多模块工程的库/聚合模块不产出;
/// 同一目录同时存在 build.gradle 与 build.gradle.kts 时按 (dir, tool) 去重。
pub(crate) fn java_builds_from_files(dir: &Path, files: &[PathBuf]) -> Vec<JavaBuildGroup> {
    let mut groups: Vec<JavaBuildGroup> = Vec::new();
    for rel in files {
        let file_name = rel.file_name().and_then(|n| n.to_str()).unwrap_or("");
        let (tool, marker) = match file_name {
            "pom.xml" => (JavaBuildTool::Maven, POM_MARKER),
            "build.gradle" | "build.gradle.kts" => (JavaBuildTool::Gradle, GRADLE_MARKER),
            _ => continue,
        };
        let parent = rel.parent().filter(|p| !p.as_os_str().is_empty());
        let dir_rel = parent.map(walk::to_slash).unwrap_or_else(|| ".".into());
        if groups.iter().any(|g| g.dir == dir_rel && g.tool == tool) {
            continue;
        }
        let Some(content) = read_capped(&dir.join(rel)) else {
            continue;
        };
        if !content.contains(marker) {
            continue;
        }
        let (run_dir, run_command, more_actions) = build_run_spec(dir, &dir_rel, tool);
        groups.push(JavaBuildGroup {
            dir: dir_rel,
            tool,
            run_dir,
            run_command,
            more_actions,
        });
    }
    // 根目录优先,其余按目录字典序(与 package scripts 分组一致)
    groups.sort_by(|a, b| (&a.dir != ".", &a.dir).cmp(&(&b.dir != ".", &b.dir)));
    groups
}

/// 组装 Spring Boot 运行命令与常用操作。返回 (run_dir, run_command, more_actions),
/// run_dir 为相对项目根的目录("." = 项目根)。
///
/// 多模块工程不能在子模块目录里直接跑:子 pom 的父链与 dependencyManagement
/// import 的 BOM 是未安装的 SNAPSHOT,模块内 reactor 只有自己,解析必然失败
/// (实测 ruoyi-vue-pro 的 yudao-server)。两条捷径都走不通:
/// - 根目录 `mvn spring-boot:run -pl <模块> -am`:直接 goal 会作用于 -am 带入的
///   所有模块,在非应用模块上报「找不到主类」;
/// - `-pl <模块> -am install` 后再跑:import 的 BOM 模块(如 yudao-dependencies)
///   不在 -am 依赖闭包里,仍解析不到。
///
/// 因此子模块统一在根目录两段式:整仓 install -DskipTests 把父链/BOM/兄弟模块
/// 装进本地仓库,再 `-f <模块>/pom.xml` 单模块运行(此时全部可解析,插件版本
/// 来自模块自身声明,前缀也可从模块 pom 解析)。Gradle 原生支持任务路径,一条命令即可。
///
/// 生命周期目标(clean/package 等)没有直接 goal 的作用域问题:根 reactor 解析
/// 覆盖 BOM,子模块用 `-pl <模块> [-am]` 即可。
fn build_run_spec(
    root: &Path,
    dir_rel: &str,
    tool: JavaBuildTool,
) -> (String, String, Vec<JavaCommandAction>) {
    // Maven 工程可能嵌在未登记为项目根的前后端仓库中。此时应在最外层 Maven
    // 根工程执行，不能在既没有 pom.xml 也没有 wrapper 的仓库根目录执行。
    let (maven_run_dir, maven_module) = maven_execution_context(root, dir_rel);
    let maven_root = root.join(&maven_run_dir);

    // wrapper 只在实际构建根目录探测(标准布局;gradle 子项目无独立 wrapper)。
    // 是否加 `./` 前缀跟随「实际用了哪个命令」而非平台:`./mvnw` / `./gradlew` 是项目内
    // 相对路径,必须显式前缀(unix 不在 PATH 里,且 Windows 用 `mvnw.cmd` 可直接解析);
    // 回退到系统命令 `mvn` / `gradle` 时一律不加——`./mvn` 会去项目目录找不存在的文件,
    // 让无 wrapper 的工程在 macOS/Linux 上整个 Java 运行与生命周期命令全部失败。
    let (maven_cmd, gradle_cmd) = (
        wrapper_or_system(
            &maven_root,
            &["mvnw", "mvnw.cmd"],
            wrapper_name(JavaBuildTool::Maven),
            "mvn",
        ),
        wrapper_or_system(
            root,
            &["gradlew", "gradlew.bat"],
            wrapper_name(JavaBuildTool::Gradle),
            "gradle",
        ),
    );

    let action = |key: &str, command: String| JavaCommandAction {
        key: key.to_string(),
        command,
    };

    let (command, more_actions) = match tool {
        JavaBuildTool::Maven => match maven_module.as_deref() {
            None => (
                format!("{maven_cmd} spring-boot:run {SPRING_BOOT_RUN_FLAGS}"),
                vec![
                    action("java.clean", format!("{maven_cmd} clean")),
                    action("java.package", format!("{maven_cmd} package -DskipTests")),
                    action("java.install", format!("{maven_cmd} install -DskipTests")),
                    action("java.test", format!("{maven_cmd} test")),
                ],
            ),
            Some(module) => (
                format!(
                    "{maven_cmd} install -DskipTests \
                     && {maven_cmd} -f {module}/pom.xml spring-boot:run {SPRING_BOOT_RUN_FLAGS}"
                ),
                vec![
                    action("java.clean", format!("{maven_cmd} clean -pl {module}")),
                    action(
                        "java.package",
                        format!("{maven_cmd} package -DskipTests -pl {module} -am"),
                    ),
                    action(
                        "java.install",
                        format!("{maven_cmd} install -DskipTests -pl {module} -am"),
                    ),
                    action("java.test", format!("{maven_cmd} test -pl {module} -am")),
                ],
            ),
        },
        JavaBuildTool::Gradle if dir_rel == "." => (
            format!("{gradle_cmd} bootRun"),
            vec![
                action("java.clean", format!("{gradle_cmd} clean")),
                action("java.build", format!("{gradle_cmd} build")),
                action("java.test", format!("{gradle_cmd} test")),
            ],
        ),
        // 子项目任务路径:a/b -> :a:b:bootRun
        JavaBuildTool::Gradle => {
            let path = dir_rel.replace('/', ":");
            (
                format!("{gradle_cmd} :{path}:bootRun"),
                vec![
                    action("java.clean", format!("{gradle_cmd} :{path}:clean")),
                    action("java.build", format!("{gradle_cmd} :{path}:build")),
                    action("java.test", format!("{gradle_cmd} :{path}:test")),
                ],
            )
        }
    };
    let run_dir = match tool {
        JavaBuildTool::Maven => maven_run_dir,
        JavaBuildTool::Gradle => ".".to_string(),
    };
    (run_dir, command, more_actions)
}

/// 返回 Maven 的实际执行目录，以及相对该目录的模块路径。
/// 项目根本身是 Maven 工程时保持原行为；否则使用最外层的上级 Maven 工程，
/// 让 install 能解析完整 reactor。若模块没有上级 POM，则作为独立工程直接运行。
fn maven_execution_context(root: &Path, dir_rel: &str) -> (String, Option<String>) {
    if dir_rel == "." {
        return (".".to_string(), None);
    }
    if root.join("pom.xml").is_file() {
        return (".".to_string(), Some(dir_rel.to_string()));
    }

    let module = Path::new(dir_rel);
    let mut execution_root = None;
    let mut ancestor = module.parent();
    while let Some(path) = ancestor {
        if path.as_os_str().is_empty() {
            break;
        }
        // 不提前退出：嵌套父工程应使用仓库内最外层的 POM 作为 reactor 根。
        if root.join(path).join("pom.xml").is_file() {
            execution_root = Some(path);
        }
        ancestor = path.parent();
    }

    if let Some(build_root) = execution_root {
        let module_rel = module
            .strip_prefix(build_root)
            .expect("Maven 模块应位于其构建根目录内");
        return (walk::to_slash(build_root), Some(walk::to_slash(module_rel)));
    }

    (dir_rel.to_string(), None)
}

/// 选出要执行的命令:项目根存在 wrapper 时用 wrapper(类 Unix 加 `./` 前缀才能在
/// 项目目录里执行,Windows 直接写 `mvnw` / `mvnw.cmd` 即可被 cmd 解析),否则回退到
/// 系统命令并且**不加任何前缀**。
fn wrapper_or_system(root: &Path, names: &[&str], wrapper: &str, system: &str) -> String {
    if has_any(root, names) {
        if cfg!(windows) {
            wrapper.to_string()
        } else {
            format!("./{wrapper}")
        }
    } else {
        system.to_string()
    }
}

/// wrapper 文件在 Windows 与类 Unix 上名字相同(mvnw/gradlew),无需平台分支
fn wrapper_name(tool: JavaBuildTool) -> &'static str {
    match tool {
        JavaBuildTool::Maven => "mvnw",
        JavaBuildTool::Gradle => "gradlew",
    }
}

fn has_any(dir: &Path, names: &[&str]) -> bool {
    names.iter().any(|n| dir.join(n).exists())
}

/// 读取文件内容,超过上限即截断(标记检测只需头部,UTF-8 无效字节按损失替换)
fn read_capped(path: &Path) -> Option<String> {
    let mut file = std::fs::File::open(path).ok()?;
    let mut buf = vec![0u8; MAX_BUILD_FILE_BYTES];
    let mut filled = 0;
    loop {
        match file.read(&mut buf[filled..]) {
            Ok(0) => break,
            Ok(n) => {
                filled += n;
                if filled == buf.len() {
                    break;
                }
            }
            Err(_) => return None,
        }
    }
    buf.truncate(filled);
    Some(String::from_utf8_lossy(&buf).into_owned())
}
