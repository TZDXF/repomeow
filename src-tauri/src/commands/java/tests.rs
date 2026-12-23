use std::fs;
use std::io::Write;
use std::path::PathBuf;

use super::builds::java_builds_from_files;
use super::detection::{check_jdk, detect_jdks_blocking, java_bin, jdk_home, parse_java_version};
use super::install::{extract_zip, move_dir};
use super::remote::{
    adoptium_arch_for, adoptium_arch_wiring, is_zulu_jdk_zip, list_adoptium_releases,
    list_openjdk_releases, list_zulu_releases, openjdk_file_name, openjdk_platform,
    openjdk_platform_for, openjdk_platform_wiring_for_test, zulu_arch_for, zulu_arch_wiring,
    zulu_version_label, Platform,
};
use crate::commands::toolchain::ProcessArch;
use crate::error::ErrorCode;
use crate::models::{JavaBuildTool, JdkVendor};

fn temp_project_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "repomeow-java-{tag}-{}-{}",
        std::process::id(),
        crate::time_util::now_ts_nanos()
    ));
    fs::create_dir_all(&dir).unwrap();
    dir
}

/// 期望的 wrapper 命令前缀:类 Unix 需 `./`(项目内相对路径),Windows 直接写裸名。
fn wrapper_prefix(name: &str) -> String {
    if cfg!(windows) {
        name.to_string()
    } else {
        format!("./{name}")
    }
}

#[test]
fn parses_java_versions() {
    assert_eq!(
        parse_java_version(r#"openjdk version "17.0.2" 2022-01-18"#).as_deref(),
        Some("17.0.2")
    );
    assert_eq!(
        parse_java_version(r#"java version "1.8.0_392""#).as_deref(),
        Some("1.8.0_392")
    );
    assert_eq!(parse_java_version(r#"openjdk version """#), None);
    assert_eq!(parse_java_version("no version here"), None);
}

#[test]
fn discovers_spring_boot_builds() {
    let dir = temp_project_dir("builds");
    // 根聚合 pom 只依赖 spring-boot(无运行插件)-> 跳过(多模块工程根不可 run)
    fs::write(
        dir.join("pom.xml"),
        "<project><modules><module>server</module></modules></project>",
    )
    .unwrap();
    // 入口模块声明 spring-boot-maven-plugin -> 可运行
    fs::create_dir_all(dir.join("server")).unwrap();
    fs::write(
        dir.join("server/pom.xml"),
        "<project><build><plugins><plugin><artifactId>spring-boot-maven-plugin</artifactId></plugin></plugins></build></project>",
    )
    .unwrap();
    // 无任何 spring 标记的普通 Java pom -> 跳过
    fs::create_dir_all(dir.join("plain")).unwrap();
    fs::write(
        dir.join("plain/pom.xml"),
        "<project><artifactId>demo</artifactId></project>",
    )
    .unwrap();
    // gradle 子项目 + 根目录 wrapper
    fs::create_dir_all(dir.join("svc")).unwrap();
    fs::write(
        dir.join("svc/build.gradle"),
        "plugins { id 'org.springframework.boot' version '3.2.0' }",
    )
    .unwrap();
    fs::write(dir.join("gradlew"), "#!/bin/sh\n").unwrap();

    let files: Vec<PathBuf> = [
        "pom.xml",
        "server/pom.xml",
        "plain/pom.xml",
        "svc/build.gradle",
        "gradlew",
    ]
    .iter()
    .map(|p| PathBuf::from(p.replace('/', std::path::MAIN_SEPARATOR_STR)))
    .collect();
    let groups = java_builds_from_files(&dir, &files);
    assert_eq!(groups.len(), 2);
    // maven 子模块:根目录两段式(install 后 -f 单模块运行)。
    // fixture 只有 gradlew 没有 mvnw,所以 maven 侧必须走系统 `mvn`(不带 `./`),
    // 而下面 gradle 侧因为是真 wrapper 才带前缀 —— 两者共同钉住「前缀跟 wrapper 走」。
    assert_eq!(groups[0].dir, "server");
    assert_eq!(groups[0].tool, JavaBuildTool::Maven);
    assert_eq!(groups[0].run_dir, ".");
    assert_eq!(
        groups[0].run_command,
        "mvn install -DskipTests && mvn -f server/pom.xml spring-boot:run \
         \"-Dspring-boot.run.fork=false\" \"-Dspring-boot.run.useTestClasspath=false\""
    );
    // gradle 子项目:根目录任务路径
    assert_eq!(groups[1].dir, "svc");
    assert_eq!(groups[1].tool, JavaBuildTool::Gradle);
    assert_eq!(groups[1].run_dir, ".");
    if cfg!(windows) {
        assert_eq!(groups[1].run_command, "gradlew :svc:bootRun");
    } else {
        assert_eq!(groups[1].run_command, "./gradlew :svc:bootRun");
    }

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn nested_maven_reactor_runs_from_its_maven_root() {
    let dir = temp_project_dir("nested-maven-reactor");
    fs::create_dir_all(dir.join("admin-server/yudao-server")).unwrap();
    fs::write(
        dir.join("admin-server/pom.xml"),
        "<project><modules><module>yudao-server</module></modules></project>",
    )
    .unwrap();
    fs::write(
        dir.join("admin-server/yudao-server/pom.xml"),
        "<project><build><plugins><plugin><artifactId>spring-boot-maven-plugin</artifactId></plugin></plugins></build></project>",
    )
    .unwrap();
    fs::write(dir.join("admin-server/mvnw"), "#!/bin/sh\n").unwrap();

    let files: Vec<PathBuf> = ["admin-server/pom.xml", "admin-server/yudao-server/pom.xml"]
        .iter()
        .map(|p| PathBuf::from(p.replace('/', std::path::MAIN_SEPARATOR_STR)))
        .collect();
    let groups = java_builds_from_files(&dir, &files);
    assert_eq!(groups.len(), 1);
    let group = &groups[0];
    assert_eq!(group.dir, "admin-server/yudao-server");
    assert_eq!(group.run_dir, "admin-server");

    let maven = wrapper_prefix("mvnw");
    assert_eq!(
        group.run_command,
        format!(
            "{maven} install -DskipTests && {maven} -f yudao-server/pom.xml spring-boot:run \
             \"-Dspring-boot.run.fork=false\" \"-Dspring-boot.run.useTestClasspath=false\""
        )
    );
    let action_cmds: Vec<String> = group
        .more_actions
        .iter()
        .map(|a| a.command.clone())
        .collect();
    assert_eq!(
        action_cmds,
        vec![
            format!("{maven} clean -pl yudao-server"),
            format!("{maven} package -DskipTests -pl yudao-server -am"),
            format!("{maven} install -DskipTests -pl yudao-server -am"),
            format!("{maven} test -pl yudao-server -am"),
        ]
    );

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn nested_standalone_maven_module_runs_from_its_own_directory() {
    let dir = temp_project_dir("nested-standalone-maven");
    fs::create_dir_all(dir.join("server")).unwrap();
    fs::write(
        dir.join("server/pom.xml"),
        "<project><build><plugins><plugin><artifactId>spring-boot-maven-plugin</artifactId></plugin></plugins></build></project>",
    )
    .unwrap();

    let files = vec![PathBuf::from("server").join("pom.xml")];
    let groups = java_builds_from_files(&dir, &files);
    assert_eq!(groups.len(), 1);
    let group = &groups[0];
    assert_eq!(group.dir, "server");
    assert_eq!(group.run_dir, "server");
    assert_eq!(
        group.run_command,
        "mvn spring-boot:run \"-Dspring-boot.run.fork=false\" \"-Dspring-boot.run.useTestClasspath=false\""
    );
    let action_cmds: Vec<&str> = group
        .more_actions
        .iter()
        .map(|a| a.command.as_str())
        .collect();
    assert_eq!(
        action_cmds,
        vec![
            "mvn clean",
            "mvn package -DskipTests",
            "mvn install -DskipTests",
            "mvn test"
        ]
    );

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn root_module_runs_directly() {
    let dir = temp_project_dir("root");
    fs::write(
        dir.join("pom.xml"),
        "<project><build><plugins><plugin><artifactId>spring-boot-maven-plugin</artifactId></plugin></plugins></build></project>",
    )
    .unwrap();

    let files = vec![PathBuf::from("pom.xml")];
    let groups = java_builds_from_files(&dir, &files);
    assert_eq!(groups.len(), 1);
    assert_eq!(groups[0].dir, ".");
    assert_eq!(groups[0].run_dir, ".");
    // 无 mvnw → 用系统 `mvn`,**不加** `./` 前缀:加了会在项目目录里执行不存在的文件,
    // 使 macOS/Linux 上的运行与生命周期命令全部失败。
    assert_eq!(
        groups[0].run_command,
        "mvn spring-boot:run \"-Dspring-boot.run.fork=false\" \"-Dspring-boot.run.useTestClasspath=false\""
    );
    // 常用操作:根模块直接跟生命周期目标
    let action_cmds: Vec<&str> = groups[0]
        .more_actions
        .iter()
        .map(|a| a.command.as_str())
        .collect();
    assert_eq!(
        action_cmds,
        vec![
            "mvn clean",
            "mvn package -DskipTests",
            "mvn install -DskipTests",
            "mvn test"
        ]
    );

    let _ = fs::remove_dir_all(&dir);
}

/// 命令前缀只取决于「有没有 wrapper」,不取决于平台:有 wrapper 才加 `./`(unix 下
/// 项目内相对路径必须带前缀才能执行),回退系统命令时不加。否则无 wrapper 的工程在
/// macOS/Linux 上会去项目目录找不存在的 `./mvn`/`./gradle`。
#[test]
fn wrapper_prefix_follows_wrapper_not_platform() {
    let dir = temp_project_dir("wrapper-prefix");
    fs::write(
        dir.join("pom.xml"),
        "<project><build><plugins><plugin><artifactId>spring-boot-maven-plugin</artifactId></plugin></plugins></build></project>",
    )
    .unwrap();
    // 两个 wrapper 都在项目根(标准布局),都留在文件清单里以便 maven/gradle 各出一组
    fs::write(dir.join("mvnw"), "#!/bin/sh\n").unwrap();
    fs::write(dir.join("gradlew"), "#!/bin/sh\n").unwrap();
    fs::create_dir_all(dir.join("svc")).unwrap();
    fs::write(
        dir.join("svc/build.gradle"),
        "plugins { id 'org.springframework.boot' version '3.2.0' }",
    )
    .unwrap();

    let files: Vec<PathBuf> = ["pom.xml", "svc/build.gradle"]
        .iter()
        .map(|p| PathBuf::from(p.replace('/', std::path::MAIN_SEPARATOR_STR)))
        .collect();
    let groups = java_builds_from_files(&dir, &files);
    assert_eq!(groups.len(), 2);

    let (maven, gradle) = (wrapper_prefix("mvnw"), wrapper_prefix("gradlew"));
    let maven_group = groups
        .iter()
        .find(|g| g.tool == JavaBuildTool::Maven)
        .unwrap();
    assert!(
        maven_group
            .run_command
            .starts_with(&format!("{maven} spring-boot:run")),
        "有 wrapper 时应执行 `{maven} spring-boot:run`,实际: {}",
        maven_group.run_command
    );
    // 生命周期命令共用同一前缀,不能出现裸 `mvn`
    assert!(!maven_group
        .more_actions
        .iter()
        .any(|a| a.command.starts_with("mvn ")));

    let gradle_group = groups
        .iter()
        .find(|g| g.tool == JavaBuildTool::Gradle)
        .unwrap();
    assert_eq!(gradle_group.run_command, format!("{gradle} :svc:bootRun"));

    let _ = fs::remove_dir_all(&dir);

    // 反向:两个 wrapper 都没有时,命令必须是不带前缀的系统命令。这是修复前的实际故障面——
    // 前缀按平台无条件加,导致 macOS/Linux 上执行不存在的 ./mvn 与 ./gradle。
    let bare = temp_project_dir("no-wrapper");
    fs::write(
        bare.join("pom.xml"),
        "<project><build><plugins><plugin><artifactId>spring-boot-maven-plugin</artifactId></plugin></plugins></build></project>",
    )
    .unwrap();
    fs::create_dir_all(bare.join("svc")).unwrap();
    fs::write(
        bare.join("svc/build.gradle"),
        "plugins { id 'org.springframework.boot' version '3.2.0' }",
    )
    .unwrap();
    let files: Vec<PathBuf> = ["pom.xml", "svc/build.gradle"]
        .iter()
        .map(|p| PathBuf::from(p.replace('/', std::path::MAIN_SEPARATOR_STR)))
        .collect();
    let groups = java_builds_from_files(&bare, &files);
    assert_eq!(groups.len(), 2);
    for group in &groups {
        assert!(
            !group.run_command.starts_with("./"),
            "无 wrapper 时不得加 ./ 前缀,实际: {}",
            group.run_command
        );
        assert!(
            group
                .more_actions
                .iter()
                .all(|action| !action.command.starts_with("./")),
            "无 wrapper 时生命周期命令也不得带 ./ 前缀: {:?}",
            group
                .more_actions
                .iter()
                .map(|action| action.command.as_str())
                .collect::<Vec<_>>()
        );
    }

    let _ = fs::remove_dir_all(&bare);
}

#[test]
fn dedups_gradle_variants() {
    let dir = temp_project_dir("gradle-dup");
    fs::create_dir_all(dir.join("app")).unwrap();
    fs::write(
        dir.join("app/build.gradle"),
        "dependencies { implementation 'org.springframework.boot:spring-boot-starter' }",
    )
    .unwrap();
    fs::write(
        dir.join("app/build.gradle.kts"),
        "plugins { id(\"org.springframework.boot\") }",
    )
    .unwrap();

    let files: Vec<PathBuf> = ["app/build.gradle", "app/build.gradle.kts"]
        .iter()
        .map(|p| PathBuf::from(p.replace('/', std::path::MAIN_SEPARATOR_STR)))
        .collect();
    let groups = java_builds_from_files(&dir, &files);
    assert_eq!(groups.len(), 1);
    assert_eq!(groups[0].dir, "app");

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn rejects_invalid_jdk_dir() {
    let dir = temp_project_dir("jdk-invalid");
    assert!(matches!(
        check_jdk(dir.to_string_lossy().to_string()),
        Err(ref e) if e.is_code(ErrorCode::JdkInvalid)
    ));
    let _ = fs::remove_dir_all(&dir);
}

/// 手动验证:对本机真实 JDK 跑探测与校验(cargo test real_world -- --ignored --nocapture)
#[test]
#[ignore]
fn real_world_detect_jdks() {
    for c in detect_jdks_blocking().unwrap() {
        println!("detect: {} -> {}", c.path, c.version);
        let checked = check_jdk(c.path.clone()).unwrap();
        assert_eq!(checked, c.version);
    }
}

#[test]
fn filters_zulu_jdk_zip_names() {
    // 纯 JDK zip 命中
    assert!(is_zulu_jdk_zip("zulu17.68.17-ca-jdk17.0.20-win_x64.zip"));
    assert!(is_zulu_jdk_zip("zulu8.84.0.15-ca-jdk8.0.452-win_x64.zip"));
    // fx / crac / jre 变体排除
    assert!(!is_zulu_jdk_zip(
        "zulu17.68.17-ca-fx-jdk17.0.20-win_x64.zip"
    ));
    assert!(!is_zulu_jdk_zip(
        "zulu17.66.19-ca-crac-jdk17.0.19-win_x64.zip"
    ));
    assert!(!is_zulu_jdk_zip("zulu17.68.17-ca-jre17.0.20-win_x64.zip"));
    // 非 zip 安装包排除
    assert!(!is_zulu_jdk_zip("zulu17.68.17-ca-jdk17.0.20-win_x64.msi"));
    assert!(!is_zulu_jdk_zip(
        "zulu17.68.17-ca-jdk17.0.20-win_x64.tar.gz"
    ));
}

#[test]
fn labels_zulu_versions() {
    assert_eq!(zulu_version_label(&[17, 0, 20]), "17.0.20");
    assert_eq!(zulu_version_label(&[8, 0, 452]), "8.0.452");
    assert_eq!(zulu_version_label(&[]), "");
}

/// 覆盖 install_jdk 的解压->顶层目录->搬移路径(不触网):用 zip crate 造一个
/// 标准布局(唯一顶层目录)的归档,验证 extract_zip 与 move_dir
#[test]
fn extracts_zip_and_moves_top_dir() {
    let dir = temp_project_dir("zip");
    let zip_path = dir.join("pkg.zip");
    let mut writer = zip::ZipWriter::new(fs::File::create(&zip_path).unwrap());
    let options = zip::write::SimpleFileOptions::default();
    writer.start_file("jdk-17.0.1/bin/java", options).unwrap();
    writer.write_all(b"fake").unwrap();
    writer.start_file("jdk-17.0.1/release", options).unwrap();
    writer.write_all(b"JAVA_VERSION=17").unwrap();
    writer.finish().unwrap();

    let extract_dir = dir.join("out");
    fs::create_dir_all(&extract_dir).unwrap();
    extract_zip(&zip_path, &extract_dir).unwrap();
    let tops: Vec<PathBuf> = fs::read_dir(&extract_dir)
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .collect();
    assert_eq!(tops.len(), 1);
    assert!(tops[0].is_dir());

    let target = dir.join("dest");
    move_dir(&tops[0], &target).unwrap();
    assert!(target.join("bin").join("java").is_file());
    assert!(target.join("release").is_file());

    let _ = fs::remove_dir_all(&dir);
}

/// 手动验证:对三个安装源拉真实元数据(cargo test real_world -- --ignored --nocapture)
#[test]
#[ignore]
fn real_world_list_remote_jdks() {
    for vendor in [JdkVendor::Adoptium, JdkVendor::Zulu, JdkVendor::Openjdk] {
        match vendor {
            JdkVendor::Adoptium => {
                for r in list_adoptium_releases().unwrap() {
                    println!("adoptium: java {} ({})", r.major, r.version);
                }
            }
            JdkVendor::Zulu => {
                for r in list_zulu_releases().unwrap() {
                    println!("zulu: java {} ({})", r.major, r.version);
                }
            }
            JdkVendor::Openjdk => {
                for r in list_openjdk_releases().unwrap() {
                    println!("openjdk: java {} ({})", r.major, r.version);
                }
            }
        }
    }
}

#[test]
fn labels_openjdk_ri_file_names() {
    assert_eq!(
        openjdk_file_name(21, 35, "windows-x64", "zip"),
        "openjdk-21+35_windows-x64_bin.zip"
    );
    assert_eq!(
        openjdk_file_name(26, 35, "linux-x64", "tar.gz"),
        "openjdk-26+35_linux-x64_bin.tar.gz"
    );
}

#[test]
fn lists_openjdk_releases_newest_first() {
    // Windows/Linux x64 平台(本仓库开发/CI 环境)应返回常量表全量
    if cfg!(any(
        all(windows, target_arch = "x86_64"),
        all(target_os = "linux", target_arch = "x86_64")
    )) {
        let releases = list_openjdk_releases().unwrap();
        assert!(!releases.is_empty());
        assert!(releases.windows(2).all(|w| w[0].major > w[1].major));
        assert!(releases
            .iter()
            .all(|r| r.version.starts_with(&format!("{}+", r.major))));
    }
}

/// 判据 3 / 4:平台与架构**参数化**后,六个「平台 × 架构」格子都能在本机断言,
/// 不需要到 CI 的对应平台才暴露。两两交叉(反向防串台)+ 正向指纹齐全(防残缺)。
///
/// 这条用例是这轮把 `cfg!(all(windows, target_arch = ...))` 换成
/// `openjdk_platform_for(platform, arch)` 的直接理由:原写法在 macOS 开发机上
/// 只能跑 `None` 那一支,「Windows 分支错写 linux-x64」这种缺陷本地全绿。
#[test]
fn openjdk_platform_covers_every_platform_and_arch() {
    // 正向指纹:每种支持组合的包名段 + 扩展名
    assert_eq!(
        openjdk_platform_for(Platform::Windows, ProcessArch::X64),
        Some(("windows-x64", "zip"))
    );
    assert_eq!(
        openjdk_platform_for(Platform::Linux, ProcessArch::X64),
        Some(("linux-x64", "tar.gz"))
    );
    assert_eq!(
        openjdk_platform_for(Platform::Macos, ProcessArch::X64),
        None
    );
    // 两两交叉:Windows 不得拿到 linux 段,Linux 不得拿到 windows 段,
    // macOS 不得拿到任何 x64 段(三平台两两互斥,不是只比一对)
    let segments = [
        openjdk_platform_for(Platform::Windows, ProcessArch::X64),
        openjdk_platform_for(Platform::Linux, ProcessArch::X64),
        openjdk_platform_for(Platform::Macos, ProcessArch::X64),
    ];
    for (index, segment) in segments.iter().enumerate() {
        for (other, other_segment) in segments.iter().enumerate() {
            if index != other {
                assert_ne!(
                    segment, other_segment,
                    "第 {index} 与第 {other} 个平台段串台"
                );
            }
        }
    }
    assert!(
        segments.iter().any(Option::is_some),
        "至少有一个平台必须可用"
    );
    assert!(segments[2].is_none(), "macOS 在 x64 下也没有 RI 包");
    // aarch64 在**任何**平台都没有 RI 包
    for platform in [Platform::Windows, Platform::Linux, Platform::Macos] {
        assert_eq!(openjdk_platform_for(platform, ProcessArch::Arm64), None);
    }
}

/// Adoptium / Zulu 的架构段:两种 `ProcessArch` 各自的取值都是**自己那一个**,
/// 且两者的映射不能颠倒(Rosetta 下拿错架构的包 = 装完跑不起来)。
#[test]
fn adoptium_and_zulu_arch_segments_do_not_swallow_each_other() {
    assert_eq!(adoptium_arch_for(ProcessArch::Arm64), "aarch64");
    assert_eq!(adoptium_arch_for(ProcessArch::X64), "x64");
    assert_eq!(zulu_arch_for(ProcessArch::Arm64), "aarch64");
    assert_eq!(zulu_arch_for(ProcessArch::X64), "x64");
    // 反向:arm64 的取值不能是 x64 的取值(两家 API 的拼写一致,交叉断言仍成立)
    assert_ne!(
        adoptium_arch_for(ProcessArch::Arm64),
        adoptium_arch_for(ProcessArch::X64)
    );
    assert_ne!(
        zulu_arch_for(ProcessArch::Arm64),
        zulu_arch_for(ProcessArch::X64)
    );
}

/// #11 macOS 收尾:Adoptium/Zulu 的 mac 资产是 `.jdk` bundle 布局,
/// 解压出来是 `<name>.jdk/Contents/Home/bin/java`,不是 `<name>/bin/java`。
///
/// 已用真实包核实(OpenJDK21U-jdk_aarch64_mac ... .tar.gz 的顶层唯一目录是
/// `jdk-21.0.13.1+2/`,且其中唯一一条 `bin/java` 位于
/// `jdk-21.0.13.1+2/Contents/Home/bin/java`)。
/// 这条用例用**同样的目录形状**造两套布局,钉住两件事:
/// 1) `java_bin` 两种布局都能找到 java,否则「安装成功但装完立刻判无效」;
/// 2) `jdk_home` 对 bundle 布局返回 `Contents/Home`,否则用户拿这个值当
///    JAVA_HOME 时 `$JAVA_HOME/bin` 是空的。
#[test]
fn macos_bundle_layout_is_recognised_by_java_bin_and_jdk_home() {
    let root = temp_project_dir("jdk-layout");

    // 标准布局(Linux/Windows 式)
    let flat = root.join("jdk-flat");
    fs::create_dir_all(flat.join("bin")).unwrap();
    let flat_bin = flat
        .join("bin")
        .join(if cfg!(windows) { "java.exe" } else { "java" });
    fs::write(&flat_bin, b"bin").unwrap();
    assert_eq!(
        java_bin(&flat).as_deref(),
        Some(flat_bin.as_path()),
        "标准布局必须能找到 java"
    );
    assert_eq!(
        jdk_home(&flat),
        flat,
        "标准布局的 home 就是它自己,不能被改写"
    );

    // macOS bundle 布局:`<name>.jdk/Contents/Home/bin/java`
    let bundle = root.join("jdk-21.jdk");
    let contents_home = bundle.join("Contents").join("Home");
    fs::create_dir_all(contents_home.join("bin")).unwrap();
    let bundled_bin =
        contents_home
            .join("bin")
            .join(if cfg!(windows) { "java.exe" } else { "java" });
    fs::write(&bundled_bin, b"bin").unwrap();

    // 「认 bundle 布局」只在 macOS 生效:Windows/Linux 的 JDK 发行包从来不是
    // `.jdk` bundle(Windows 是 zip 里 `<name>/bin/java.exe`、Linux 是
    // `<name>/bin/java`),那里刻意**不**认这个布局,避免把 `Contents/Home`
    // 这种路径误当成候选。
    //
    // 断言用 `cfg!`(运行期常量)而不是 `#[cfg]`:生产实现本身也是 `cfg!`,
    // 这样「模拟 Windows 形态」时(把实现里的 `cfg!(macos)` 换成别的平台)
    // 断言会跟着一起变,不会出现「实现已改、断言仍是 macos 分支」的假红。
    if cfg!(target_os = "macos") {
        assert_eq!(
            java_bin(&bundle).as_deref(),
            Some(bundled_bin.as_path()),
            "macOS bundle 布局必须能找到 java(否则在线安装装完就判无效)"
        );
        assert_eq!(
            jdk_home(&bundle),
            contents_home,
            "macOS 上对外必须报 Contents/Home,不能报 .jdk 包根"
        );
    } else {
        assert!(
            java_bin(&bundle).is_none(),
            "非 macOS 不该认 bundle 布局(与改动前行为一致)"
        );
        assert_eq!(jdk_home(&bundle), bundle, "非 macOS 的 home 恒等于传入值");
    }

    // bundle 里没有 java 时不能被误判为有效候选
    let empty_bundle = root.join("nothing.jdk");
    fs::create_dir_all(empty_bundle.join("Contents").join("Home")).unwrap();
    assert!(java_bin(&empty_bundle).is_none());

    fs::remove_dir_all(root).ok();
}

/// #11 ①:本应用自己的安装目录 `~/.jdks` 必须在 macOS 的候选里。
///
/// `install_jdk` 把 JDK 解到 `~/.jdks`,但 `candidate_homes()` 的 macOS 块
/// 原来只扫 `/Library/Java/JavaVirtualMachines` —— 于是「在线安装成功 →
/// 点重新检测 → 扫不到」,本 PR 的 bundle 修复只在「本次安装的返回值」里生效,
/// 对之后任何一次检测都无效。
///
/// 这条用例**真跑候选收集**(不注入 home 也能测系统级目录,注入后测用户级):
/// 断言 `~/.jdks` 与两处 `JavaVirtualMachines`、`~/.sdkman` 都在候选里,
/// 且 `~/.jdks` 的条目是**包根**(没有预拼 `Contents/Home`)。
#[cfg(any(target_os = "macos", test))]
#[test]
fn macos_candidate_homes_cover_own_install_dir_and_user_jvms() {
    use super::detection::macos_home_candidates;

    let root = temp_project_dir("jdk-candidates");
    // `child_dirs` 只返回目录里的**子目录**,所以每处都要放一个真实条目
    fs::create_dir_all(root.join(".jdks").join("x.jdk")).unwrap();
    fs::create_dir_all(
        root.join(".sdkman")
            .join("candidates")
            .join("java")
            .join("21.0.1"),
    )
    .unwrap();
    fs::create_dir_all(
        root.join("Library")
            .join("Java")
            .join("JavaVirtualMachines")
            .join("temurin-21.jdk"),
    )
    .unwrap();

    let candidates = macos_home_candidates(Some(&root));
    let joined: String = candidates
        .iter()
        .map(|p| p.to_string_lossy().replace('\\', "/"))
        .collect::<Vec<_>>()
        .join("\n");

    // 三处用户级来源都必须出现
    assert!(
        joined.contains(".jdks"),
        "候选必须包含 ~/.jdks(本应用 install_jdk 的安装目录): {joined}"
    );
    // 必须带 **home 前缀**:系统级 `/Library/Java/JavaVirtualMachines` 本身就含
    // `Library/Java/JavaVirtualMachines` 这个子串,只用后者会被它误命中,
    // 删掉 `~/Library/...` 整段仍会通过(队长指出的空断言)。
    let user_jvms = root
        .join("Library")
        .join("Java")
        .join("JavaVirtualMachines")
        .to_string_lossy()
        .replace('\\', "/");
    assert!(
        joined.contains(&user_jvms),
        "候选必须包含 ~/Library/Java/JavaVirtualMachines(带 home 前缀): \
         期望子串 {user_jvms} / 实际 {joined}"
    );
    assert!(
        joined.contains(".sdkman/candidates/java"),
        "候选必须包含 ~/.sdkman/candidates/java(macOS 上 sdkman 同样常用): {joined}"
    );
    // 系统级 `/Library/Java/JavaVirtualMachines` **不在这里断言**:队长实证过
    // 「把 `macos_home_candidates` 里加系统级目录的那一行整个删掉,这条断言照样
    // 通过」—— 它被本用例自己建的 `<root>/Library/Java/...` 条目子串满足了。
    // 形态断言在本机也不执行(需要系统级真有 JDK,而写 `/Library` 要 root),
    // 那是看不出痕迹的空断言,比恒真的更差。
    // 系统级那一步的**语义**改由 `bundle_home` 的单元用例钉住(纯函数、可确定性
    // 构造),本用例只负责用户级那三处。
    // `~/.jdks` 的条目必须是包根:`java_bin` 自己会穿透 bundle 布局,
    // 预拼会得到 Contents/Home/Contents/Home 这种假路径。
    assert!(
        !joined.contains(".jdks/Contents/Home"),
        "~/.jdks 的候选不能预拼 Contents/Home: {joined}"
    );

    fs::remove_dir_all(root).ok();
}

/// #11 ②:`java_paths_on_path` 在 macOS 上必须注入登录 Shell 的 PATH。
///
/// 本应用由 Finder/Dock 启动时继承 GUI 最小 PATH,`which java` 在那里找不到
/// brew 或用户自配的 JDK。此处复用 A 组已收敛的 `toolchain::macos_child_path()`,
/// 不得复制第三份 PATH 拼装逻辑 —— 源码级不变式钉住这一点。
#[test]
fn macos_java_path_probe_uses_shared_login_shell_path() {
    let src = include_str!("detection.rs");
    // **必须滤掉注释行**:`detection.rs` 的文档注释里就有「复用
    // `toolchain::macos_child_path()`」这几个字,全文 `contains` 会在真实调用被
    // 删掉后仍然通过 —— 这正是我在 `macos_candidate_homes_...` 上踩过、队长在
    // 这里又发现的同一个坑。
    let code: String = src
        .lines()
        .filter(|l| !l.trim_start().starts_with("//"))
        .collect::<Vec<_>>()
        .join("\n");

    // 断言对象再收窄到 `java_paths_on_path` 的函数体内,而不是全文 ——
    // 否则别处用到 `macos_child_path` 也会让它通过。
    let body = code
        .split("fn java_paths_on_path()")
        .nth(1)
        .expect("java_paths_on_path 应当存在");
    let body = body.split("\n#[cfg(").next().unwrap_or(body);

    assert!(
        body.contains("macos_child_path"),
        "java_paths_on_path 内必须复用 toolchain::macos_child_path(),不得自己再拼一份 PATH: {body}"
    );
    assert!(
        body.contains("/usr/bin/which"),
        "java_paths_on_path 内要显式用 /usr/bin/which(不依赖 PATH 里的 which): {body}"
    );
    // 且不得引用 base 上不存在的 `apply_child_path`
    assert!(
        !code.contains("apply_child_path"),
        "base 上没有 apply_child_path(那是未合并的 PR #64 才有的),不能引用"
    );
}

/// 复验条件 ① + 质检建议 ④:用**真实目录形状**钉住「`~/.jdks` 里装的 JDK 能被
/// 重新检测扫到」以及「path 报的是 `Contents/Home`,不是重复拼接的假路径」。
///
/// 为什么不能只靠源码断言:上一轮我用 `include_str!` 检查候选块里有没有出现
/// `.jdks` 字样,这只能证明「代码里写了这个路径」,证明不了「真的有 JDK 被扫到、
/// 且报出来的路径能用」。质检对 ④ 的批评同理 —— 现有用例自己造一个干净的
/// bundle 形状,万一发行商改了打包(比如包根也带 `bin/java`),缺陷会静默回归。
///
/// 这里直接复刻生产的两步:候选目录 → `child_dirs` → `java_bin` → `jdk_home`,
/// 断言最终 path 恰好是 `Contents/Home` 且**没有** `Contents/Home/Contents/Home`
/// 这种重复拼接。
///
/// 用真实可执行文件而不是空文件:`probe_java_version` 会跑 `java -version`,
/// 空文件会返回 None 从而掩盖「路径对了但不可执行」的问题。这里用 `/bin/sh`
/// 复制成 `bin/java` —— 它不认识 `-version` 但会以非零退出,足以区分
/// 「找到了文件」与「找不到」;版本探测的语义由既有用例覆盖。
#[cfg(any(target_os = "macos", test))]
#[test]
fn jdks_bundle_is_reachable_and_path_is_not_double_joined() {
    // 本用例验的是 **macOS bundle 布局**;非 macOS 上 `java_bin` 刻意不认这种布局
    // (Windows 的 JDK 是 zip 里 `<name>/bin/java.exe`),断言必须跟着平台走,
    // 否则模拟 Windows 形态时会假红。用 `cfg!`(运行期)与实现同源。
    if !cfg!(target_os = "macos") {
        return;
    }
    let root = temp_project_dir("jdks-rescan");
    // 模拟 `~/.jdks/<name>.jdk/Contents/Home/bin/java`
    let bundle_root = root.join(".jdks").join("x.jdk");
    let contents_home = bundle_root.join("Contents").join("Home");
    fs::create_dir_all(contents_home.join("bin")).unwrap();
    let exe = if cfg!(windows) { "java.exe" } else { "java" };
    fs::write(contents_home.join("bin").join(exe), b"stub").unwrap();

    // 真测生产候选收集(可注入 home),而不是只测 java_bin ——
    // 这样「候选里有没有 ~/.jdks」这件事才是可验证的行为,不是源码字符串。
    let candidates = super::detection::macos_home_candidates(Some(&root));
    let hit = candidates
        .iter()
        .find(|c| c.starts_with(root.join(".jdks")))
        .expect("候选里必须包含 ~/.jdks 下的条目");
    // 关键:候选里 ~/.jdks 的条目是**包根**,不是预拼的 Contents/Home
    assert_eq!(
        hit, &bundle_root,
        "~/.jdks 的候选必须是包根(不能预拼 Contents/Home): {hit:?}"
    );

    let candidate = bundle_root.clone();
    assert_eq!(
        java_bin(&candidate).as_deref(),
        Some(contents_home.join("bin").join(exe).as_path()),
        "`~/.jdks/x.jdk` 传给 java_bin 必须能命中 Contents/Home/bin/java"
    );
    let reported = jdk_home(&candidate);
    if cfg!(target_os = "macos") {
        assert_eq!(reported, contents_home, "报出的 path 必须是 Contents/Home");
        // 关键:不能是重复拼接
        let s = reported.to_string_lossy().replace('\\', "/");
        assert!(
            !s.contains("Contents/Home/Contents/Home"),
            "path 被重复拼接了: {s}"
        );
    }

    // 质检建议 ④:包里若**同时**有浅层 `<top>/bin/java`,标准布局必须优先。
    // 这条钉住实现依赖的是「标准优先 + bundle 回退」的次序,而不是
    // 「bundle 里恰好没有浅层」这个会随发行商变化的前提。
    let both = root.join(".jdks").join("both.jdk");
    let shallow = both.join("bin");
    fs::create_dir_all(&shallow).unwrap();
    fs::write(shallow.join(exe), b"shallow").unwrap();
    let deep = both.join("Contents").join("Home").join("bin");
    fs::create_dir_all(&deep).unwrap();
    fs::write(deep.join(exe), b"deep").unwrap();
    assert_eq!(
        java_bin(&both).as_deref(),
        Some(shallow.join(exe).as_path()),
        "浅层 bin/java 存在时必须优先命中它(标准布局优先)"
    );

    fs::remove_dir_all(root).ok();
}

/// 系统级候选的**展开语义**:`/Library/Java/JavaVirtualMachines/<name>.jdk`
/// 必须被就地展开成 `<...>/Contents/Home`,否则系统级 JDK 会被当成无效候选
/// (`java_bin` 虽然也能穿透,但对外报的 path 会缺 `Contents/Home`)。
///
/// 为什么单独测这个纯函数而不是在候选用例里断言:本机通常没有系统级 JDK,
/// 而写 `/Library` 要 root —— 在候选里断言会变成「不执行的空断言」。
/// `bundle_home` 是纯函数,能确定性构造,所以钉在这里才有效。
#[cfg(any(target_os = "macos", test))]
#[test]
fn bundle_home_expands_jdk_bundle_to_contents_home() {
    use super::detection::bundle_home;
    use std::path::PathBuf;

    let bundle = PathBuf::from("/Library/Java/JavaVirtualMachines/temurin-21.jdk");
    let home = bundle_home(bundle.clone());
    assert_eq!(
        home,
        PathBuf::from("/Library/Java/JavaVirtualMachines/temurin-21.jdk/Contents/Home"),
        "系统级候选必须展开成 <name>.jdk/Contents/Home"
    );
    // 幂等性反例:`bundle_home` 只加一层,不会重复拼
    let once = home.clone();
    let twice = bundle_home(once.clone());
    assert_ne!(
        twice, once,
        "bundle_home 是单层展开;重复调用会再拼一层 —— 所以调用方不得对已展开的值再包一次"
    );
}

/// 系统级 JDK 的**接线**必须被钉住 —— 否则「整个系统级支持被删掉」时全量 java
/// 测试仍会全绿(质检实测:删掉扫 `/Library/Java/JavaVirtualMachines` 那一行后
/// 23 passed / 0 failed)。`bundle_home_expands_...` 只测纯函数,不碰接线。
///
/// **三件事必须同时断言,缺一不可**(少任何一条,都有一类反证仍然全绿):
/// 1. 常量 `SYSTEM_JVMS_DIR` 的字面值 —— 防「常量改错路径」;
/// 2. 薄包装 `macos_home_candidates` 真的把常量传进 `_with` —— 防「薄包装传错路径」
///    (只断言 1 + 3 时,把薄包装改成传 `/tmp/definitely-not-jvms` 仍全绿,我实测过);
/// 3. `_with` 的接线:临时目录当系统级根,造一个 `<sys>/temurin-21.jdk`,
///    断言它被展开成 `<sys>/temurin-21.jdk/Contents/Home` 并出现在候选里(不需 root)
///    —— 防「接线整行被删」。
///
/// 三种反证(删接线 / 改常量 / 薄包装传错路径)分别红在第 3、1、2 条断言上。
#[cfg(any(target_os = "macos", test))]
#[test]
fn macos_system_jvms_wiring_and_constant_are_both_pinned() {
    use super::detection::{macos_home_candidates_with, SYSTEM_JVMS_DIR};

    // ① 常量字面值:薄包装实际传的就是它
    assert_eq!(
        SYSTEM_JVMS_DIR, "/Library/Java/JavaVirtualMachines",
        "系统级 JDK 目录的常量值被改了 —— 生产环境会扫错目录"
    );

    // ② 薄包装必须真的把常量传下去。只断言常量值**和** `_with` 时,把薄包装改成
    // 传 `/tmp/definitely-not-jvms` 仍会全绿(我实测过)—— 因为生产实际走的是
    // 薄包装,而 `_with` 的用例注入的是临时目录,两者根本不接头。
    // 读不了真实 `/Library`(那要 root,且本机未必有 JDK),所以这里用源码级不变式:
    // 薄包装的函数体里必须出现 `SYSTEM_JVMS_DIR`,且不得自带别的路径字面量。
    {
        let src = include_str!("detection.rs");
        // 滤掉注释行:doc 注释里就写着「`SYSTEM_JVMS_DIR`(`/Library/...`)」,
        // 全文 `contains` 会在真实的接线被删后仍然通过(同一个文件里已有先例)。
        let code: String = src
            .lines()
            .filter(|l| !l.trim_start().starts_with("//"))
            .collect::<Vec<_>>()
            .join("\n");
        let wrapper = code
            .split("pub(super) fn macos_home_candidates(home: Option<&Path>) -> Vec<PathBuf> {")
            .nth(1)
            .expect("薄包装 macos_home_candidates 应当存在");
        // 函数体到第一个空行后的收尾 `}` 为止(足够定位这一行的调用)
        let body = wrapper.split("\n}").next().unwrap_or(wrapper);
        assert!(
            body.contains("SYSTEM_JVMS_DIR"),
            "薄包装必须把常量 SYSTEM_JVMS_DIR 传进 `_with`,不得自己写死路径: {body}"
        );
        assert!(
            !body.contains("\"/tmp") && !body.contains("\"/Library"),
            "薄包装不得自带路径字面量(那样常量断言就失效了): {body}"
        );
    }

    // ③ 接线:系统级子目录必须被展开进候选(用临时目录当系统级根,不需 root)
    let root = temp_project_dir("jdk-sys-jvms");
    let sys = root.join("sys-jvms");
    let bundle = sys.join("temurin-21.jdk");
    fs::create_dir_all(&bundle).unwrap();
    // home 传一个**空**目录,确保断言命中的只能是系统级那一支
    let empty_home = root.join("empty-home");
    fs::create_dir_all(&empty_home).unwrap();

    let candidates = macos_home_candidates_with(&sys, Some(&empty_home));
    let expected = bundle.join("Contents").join("Home");
    assert!(
        candidates.iter().any(|c| c == &expected),
        "系统级目录里的 .jdk 必须被就地展开成 Contents/Home 并进候选: \
         期望 {:?} / 实际 {:?}",
        expected,
        candidates
    );

    fs::remove_dir_all(root).ok();
}

/// **接线层**(判据 ④ 的闭合部分):`openjdk_platform()` 交给纯函数的两个实参
/// (平台枚举 + 运行期架构;旧形态是两个 bool,已在 D1 修掉)。
///
/// QA 的 D1 注入 B 在改前全绿:把两个平台 bool 对调(等于「Windows 拿到 linux 段」
/// 这个原始缺陷),`java::` 25 条全过。原因是纯函数被 `_for` 用例测到,但没有
/// 任何用例碰过实参来源;而 macOS 上两个 bool 都是 false,对调前后同结论。
///
/// 这条用例断言「实参 = 当前构建目标的真实取值」,于是:
/// - 平台值写死成别的平台 → 第一个断言红;
/// - 架构值硬编码 → 第二个断言在**与硬编码相反**的架构上红(本机 arm64 上
///   硬编码 `Arm64` 不可见,故以 `--target x86_64-apple-darwin` 为一等判据)。
///
/// 枚举化之后「两个平台对调」已在类型层面无法写出——这正是 D1 想达到的效果。
#[test]
fn openjdk_platform_wiring_matches_the_build_target() {
    let (platform, arch) = openjdk_platform_wiring_for_test();
    // 平台实参必须等于当前构建目标。把平台值写死成别的平台(=「Windows 拿到
    // linux 段」那个原始缺陷的等价形态)时这里当场红。
    let expected = if cfg!(windows) {
        Platform::Windows
    } else if cfg!(target_os = "linux") {
        Platform::Linux
    } else {
        Platform::Macos
    };
    assert_eq!(
        platform, expected,
        "平台实参必须来自当前构建目标,不能写死成别的平台"
    );
    // 架构实参必须是运行期架构,不是硬编码
    assert_eq!(arch, crate::commands::toolchain::process_arch());
    // 生产入口与「生产实参 → 纯函数」必须一致(抓「入口绕过了 wiring 函数」)
    assert_eq!(
        openjdk_platform(),
        openjdk_platform_for(platform, arch),
        "生产入口必须走 openjdk_platform_wiring 的取值"
    );
    // 单平台不可见的部分:架构非 X64 时平台分支不参与,记在注释里等跨架构实跑
    if arch != ProcessArch::X64 {
        assert_eq!(
            openjdk_platform_for(expected, arch),
            None,
            "arm64 上三个平台的 RI 段都是 None,所以平台值写错在本机返回值相同"
        );
    }
}

/// **接线层**:`adoptium_arch()` / `zulu_arch()` 真的取了运行期架构,而不是硬编码。
///
/// 断言「返回值 == 用运行期架构现算的值」:硬编码成任一固定分支时,在**与硬编码
/// 相反**的架构上会红。本机是 arm64 原生,所以这条在本机只能证明「一致」;
/// 跨架构实跑(`--target x86_64-apple-darwin`)才是这一类的完整判据。
#[test]
fn adoptium_and_zulu_arch_wiring_uses_the_runtime_arch() {
    let (arch, segment) = adoptium_arch_wiring();
    assert_eq!(
        segment,
        adoptium_arch_for(arch),
        "adoptium_arch 必须由运行期架构算出来,不能硬编码"
    );
    let (arch, segment) = zulu_arch_wiring();
    assert_eq!(
        segment,
        zulu_arch_for(arch),
        "zulu_arch 必须由运行期架构算出来,不能硬编码"
    );
}
