//! The configuration types the first port left out: JVM (Application, Spring Boot,
//! JUnit, Tomcat), front-end and game engines (Cypress, Flutter, Godot, Unreal,
//! Unity, Xcode) and the debug-only attach types (Remote JVM Debug, Go Remote,
//! Python Remote Debug, Python Debug Server, Attach to Node.js, PHP Remote Debug,
//! Attach to Godot, JavaScript Debug). Fields, defaults and command lines follow
//! OpenIDEA's `features/run/*Type.ts`, `debugger/remote.ts` and `debugger/browser.ts`.

use super::*;

/// The classpath placeholder of `java -cp`, resolved (after a build) when launching.
pub const CLASSPATH: &str = "${classpath}";
pub const TEST_CLASSPATH: &str = "${testClasspath}";
const PROFILES_ARG: &str = "--spring.profiles.active=";

/// Kinds that launch no process: only Debug applies (OpenIDEA's `debugOnly`).
pub const DEBUG_ONLY: &[&str] = &[
    "remote-jvm",
    "go-remote",
    "python-remote",
    "python-debug-server",
    "node-remote",
    "php-remote",
    "godot-attach",
    "js-browser",
    "unity-editor",
];

pub fn debug_only(kind: &str) -> bool {
    DEBUG_ONLY.contains(&kind)
}

pub fn parse_port(v: &str) -> Option<u16> {
    let v = v.trim();
    if v.is_empty() || !v.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    v.parse::<u16>().ok().filter(|n| *n >= 1)
}

pub fn host_of(pp: &Params) -> String {
    let h = t(pp, "host");
    if h.is_empty() { "localhost".into() } else { h.into() }
}

pub fn port_of(pp: &Params, fallback: u16) -> u16 {
    parse_port(p(pp, "port")).unwrap_or(fallback)
}

/// `-agentlib:jdwp=…` for the remote JVM's command line.
pub fn jdwp_agent_args(pp: &Params) -> String {
    let listen = p(pp, "mode") == "listen";
    let jdk = match p(pp, "jdk") {
        "" => "9",
        j => j,
    };
    let port = port_of(pp, 5005);
    let opts = if listen {
        format!("transport=dt_socket,server=n,address={}:{port},suspend=y", host_of(pp))
    } else {
        format!("transport=dt_socket,server=y,suspend=n,address={}{port}", if jdk == "9" { "*:" } else { "" })
    };
    if jdk == "1.4" { format!("-Xdebug -Xrunjdwp:{opts}") } else { format!("-agentlib:jdwp={opts}") }
}

/// The text of a read-only (`Control::Output`) field.
pub fn output(tag: &str, pp: &Params) -> String {
    match tag {
        "jdwp" => jdwp_agent_args(pp),
        "delve" => format!("dlv debug --headless --listen=:{} --api-version=2 --accept-multiclient", port_of(pp, 2345)),
        "debugpy" => format!("python -m debugpy --listen 0.0.0.0:{} --wait-for-client app.py", port_of(pp, 5678)),
        "debugpyConnect" => {
            let h = host_of(pp);
            let h = if matches!(h.as_str(), "::1" | "[::1]") { "127.0.0.1".to_string() } else { h.trim_matches(['[', ']']).to_string() };
            format!(
                "import debugpy; debugpy.connect((\"{}\", {})); debugpy.wait_for_client()",
                h.replace('\\', "\\\\").replace('"', "\\\""),
                port_of(pp, 5678)
            )
        }
        "node" => format!("{} --inspect=0.0.0.0:{} app.js", if on(pp, "restart") { "nodemon" } else { "node" }, port_of(pp, 9229)),
        "xdebug" => format!(
            "php -dxdebug.mode=debug -dxdebug.start_with_request=yes -dxdebug.client_port={} script.php",
            port_of(pp, 9003)
        ),
        "godot" => "Open the project in the Godot editor and run a scene (F5 / F6)".into(),
        _ => String::new(),
    }
}

const fn out(key: &'static str, label: &'static str, tag: &'static str) -> Field {
    Field { control: Control::Output(tag), ..f(key, label) }
}

fn port_field() -> Field {
    f("port", "Port").req()
}

fn host_field() -> Field {
    f("host", "Host").req()
}

fn local_root() -> Field {
    f("localRoot", "Local root").dir().ph("Project root")
}

fn remote_root(ph: &'static str) -> Field {
    f("remoteRoot", "Remote root")
        .ph(ph)
        .hint("Where the project's sources are on the remote machine, when the paths differ")
}

fn attach(
    id: &'static str,
    label: &'static str,
    icon: &'static str,
    description: &'static str,
    defaults: fn() -> Params,
    fields: Vec<Field>,
    adapter: &'static str,
) -> RunType {
    RunType {
        id,
        label,
        icon,
        group: None,
        description,
        defaults,
        fields,
        command_line: |_| None,
        params_from: |_| None,
        owns_cwd: true,
        debug_adapter: Some(adapter),
    }
}

const SHORTEN: &[(&str, &str)] = &[
    ("", "Auto (only when the command line is too long)"),
    ("none", "None: java [options] className [args]"),
    ("jarmanifest", "JAR manifest: java -cp classpath.jar className [args]"),
    ("argfile", "@argfile (Java 9+): java @argfile className [args]"),
];
const CLASSPATHS: &[(&str, &str)] = &[(CLASSPATH, "Runtime classpath of the module"), (TEST_CLASSPATH, "Test classpath of the module")];
const TEST_KINDS: &[(&str, &str)] =
    &[("all", "All in module"), ("package", "All in package"), ("class", "Class"), ("method", "Method"), ("pattern", "Pattern")];
const CYPRESS_TYPES: &[(&str, &str)] = &[("e2e", "End-to-end"), ("component", "Component")];
const FLUTTER_MODES: &[(&str, &str)] = &[("", "Debug"), ("profile", "Profile"), ("release", "Release")];
const JDWP_MODES: &[(&str, &str)] = &[("attach", "Attach to remote JVM"), ("listen", "Listen to remote JVM")];
const JDKS: &[(&str, &str)] = &[("9", "JDK 9 or later"), ("5", "JDK 5 - 8"), ("1.4", "JDK 1.4.x")];
const BROWSERS: &[(&str, &str)] = &[("chrome", "Chrome"), ("edge", "Edge")];
const DEPLOYMENTS: &[(&str, &str)] =
    &[("artifact", "Project WAR artifact (exploded)"), ("war", "WAR file"), ("directory", "Exploded directory")];

/// `java [vm] -cp ${classpath} main [--spring.profiles.active=…] [args]`.
fn java_app(pp: &Params, spring: bool) -> Option<Line> {
    let mut a = parse_args(p(pp, "vmOptions"));
    a.push("-cp".into());
    a.push(match p(pp, "classpath") {
        "" => CLASSPATH.into(),
        c => c.into(),
    });
    let main = t(pp, "mainClass");
    if !main.is_empty() {
        a.push(main.into());
    }
    if spring && !t(pp, "activeProfiles").is_empty() {
        a.push(format!("{PROFILES_ARG}{}", t(pp, "activeProfiles")));
    }
    a.extend(parse_args(p(pp, "programArgs")));
    line(java_exe(pp), a)
}

fn java_exe(pp: &Params) -> String {
    let jre = t(pp, "jre");
    if jre.is_empty() {
        return "java".into();
    }
    let path = std::path::Path::new(jre);
    if path.is_dir() {
        return path.join("bin").join(if cfg!(windows) { "java.exe" } else { "java" }).to_string_lossy().into_owned();
    }
    jre.into()
}

fn java_app_from(c: &RunConfig, spring: bool) -> Option<Params> {
    if command_name(&c.command) != "java" {
        return None;
    }
    let cp = c.args.iter().position(|a| a == "-cp" || a == "-classpath")?;
    let classpath = c.args.get(cp + 1)?;
    let main = c.args.get(cp + 2)?;
    let mut rest: Vec<String> = c.args[cp + 3..].to_vec();
    let mut profiles = String::new();
    if spring && let Some(first) = rest.first().and_then(|a| a.strip_prefix(PROFILES_ARG)) {
        profiles = first.to_owned();
        rest.remove(0);
    }
    let mut out = params(&[
        ("mainClass", main),
        ("vmOptions", &format_args(&c.args[..cp])),
        ("programArgs", &format_args(&rest)),
        ("classpath", classpath),
    ]);
    if !profiles.is_empty() {
        out.insert("activeProfiles".into(), profiles);
    }
    if c.command != "java" {
        out.insert("jre".into(), c.command.clone());
    }
    if let Some(dir) = c.cwd.as_ref() {
        out.insert("module".into(), dir.to_string_lossy().into_owned());
    }
    Some(out)
}

fn app_fields(spring: bool) -> Vec<Field> {
    let mut v = vec![
        f("mainClass", "Main class").req().ph("e.g. com.example.Application"),
        f("vmOptions", "VM options").ph("e.g. -Xmx512m"),
        f("programArgs", "Program arguments").args(),
    ];
    if spring {
        v.push(f("activeProfiles", "Active profiles").hint("Comma separated; passed as --spring.profiles.active"));
    }
    v.extend([
        f("jre", "JRE").dir().ph("Default (the project's JDK)"),
        f("module", "Use classpath of module").dir().ph("Find by main class"),
        f("shorten", "Shorten command line").select(SHORTEN),
        f("classpath", "Classpath").select(CLASSPATHS),
    ]);
    v
}

/// JUnit through the module's build: `${build}` is replaced by Maven or Gradle in [`finish`].
fn junit_line(pp: &Params) -> Option<Line> {
    let mut a = vec![];
    match p(pp, "testKind") {
        "package" if !t(pp, "packageName").is_empty() => {
            a.push(format!("@package={}", t(pp, "packageName")));
        }
        "class" | "" if !t(pp, "className").is_empty() => a.push(format!("@class={}", t(pp, "className"))),
        "method" if !t(pp, "className").is_empty() => {
            a.push(format!("@method={}#{}", t(pp, "className"), t(pp, "methodName")));
        }
        "pattern" => {
            for pat in p(pp, "pattern").split(',').map(str::trim).filter(|s| !s.is_empty()) {
                a.push(format!("@pattern={pat}"));
            }
        }
        _ => {}
    }
    let vm = t(pp, "vmOptions");
    if !vm.is_empty() {
        a.push(format!("@vm={vm}"));
    }
    line_in("${build}", a, t(pp, "module"))
}

/// Turns JUnit's neutral arguments into Maven or Gradle ones for the module at `dir`.
pub fn junit_build_command(dir: &std::path::Path, neutral: &[String]) -> Result<(String, Vec<String>), String> {
    let gradle = ["build.gradle", "build.gradle.kts", "settings.gradle", "settings.gradle.kts"].iter().any(|f| dir.join(f).is_file());
    let maven = dir.join("pom.xml").is_file();
    if !gradle && !maven {
        return Err("JUnit configurations run through the module's Maven or Gradle build".into());
    }
    let mut tests: Vec<String> = vec![];
    let mut vm = String::new();
    for a in neutral {
        if let Some(v) = a.strip_prefix("@vm=") {
            vm = v.into();
            continue;
        }
        let (kind, v) = a.split_once('=').unwrap_or(("", a));
        tests.push(match (kind, maven && !gradle) {
            ("@package", true) => format!("{v}.**.*"),
            ("@package", false) => format!("{v}.*"),
            ("@method", false) => v.replacen('#', ".", 1),
            _ => v.into(),
        });
    }
    if maven && !gradle {
        let wrapper = dir.join(if cfg!(windows) { "mvnw.cmd" } else { "mvnw" });
        let cmd = if wrapper.is_file() { wrapper.to_string_lossy().into_owned() } else { "mvn".into() };
        let mut args = vec!["test".to_string()];
        if !tests.is_empty() {
            args.push(format!("-Dtest={}", tests.join(",")));
            args.push("-Dsurefire.failIfNoSpecifiedTests=false".into());
        }
        if !vm.is_empty() {
            args.push(format!("-DargLine={vm}"));
        }
        Ok((cmd, args))
    } else {
        let wrapper = dir.join(if cfg!(windows) { "gradlew.bat" } else { "gradlew" });
        let cmd = if wrapper.is_file() { wrapper.to_string_lossy().into_owned() } else { "gradle".into() };
        let mut args = vec!["test".to_string()];
        for t in tests {
            args.extend(["--tests".to_string(), t]);
        }
        Ok((cmd, args))
    }
}

pub(super) fn types() -> Vec<RunType> {
    vec![
        // ---------------------------------------------------------- JVM
        RunType {
            id: "application",
            label: "Application",
            icon: "class",
            group: None,
            description: "Run a Java main class",
            defaults: || params(&[("classpath", CLASSPATH)]),
            fields: app_fields(false),
            command_line: |pp| java_app(pp, false),
            params_from: |c| java_app_from(c, false),
            owns_cwd: false,
            debug_adapter: Some("java-debug"),
        },
        RunType {
            id: "spring-boot",
            label: "Spring Boot",
            icon: "springBoot",
            group: None,
            description: "Run a Spring Boot application",
            defaults: || params(&[("classpath", CLASSPATH)]),
            fields: app_fields(true),
            command_line: |pp| java_app(pp, true),
            params_from: |c| java_app_from(c, true),
            owns_cwd: false,
            debug_adapter: Some("java-debug"),
        },
        RunType {
            id: "junit",
            label: "JUnit",
            icon: "test",
            group: None,
            description: "Run JUnit tests through the module's Maven or Gradle build",
            defaults: || params(&[("testKind", "class")]),
            fields: vec![
                f("module", "Module").dir().ph("Project root"),
                f("testKind", "Test kind").select(TEST_KINDS),
                f("packageName", "Package").req().ph("e.g. com.example.service").when(|pp| p(pp, "testKind") == "package"),
                f("className", "Class")
                    .req()
                    .ph("e.g. com.example.service.UserServiceTest")
                    .when(|pp| matches!(p(pp, "testKind"), "class" | "method" | "")),
                f("methodName", "Method").req().ph("e.g. createsUser").when(|pp| p(pp, "testKind") == "method"),
                f("pattern", "Pattern")
                    .req()
                    .ph("e.g. *IT, com.example.**.*Test")
                    .hint("Test class names or patterns, comma separated")
                    .when(|pp| p(pp, "testKind") == "pattern"),
                f("vmOptions", "VM options").hint("Passed to the JVM that runs the tests, not to Maven or Gradle"),
            ],
            command_line: junit_line,
            params_from: |_| None,
            owns_cwd: true,
            debug_adapter: Some("java-debug"),
        },
        RunType {
            id: "tomcat",
            label: "Tomcat Server",
            icon: "tomcat",
            group: Some("Servers"),
            description: "Run a WAR application in a local Tomcat server",
            defaults: || {
                params(&[("deployment", "artifact"), ("httpPort", "8080"), ("jmxPort", "1099"), ("buildArtifact", "true"), ("openBrowser", "true")])
            },
            fields: vec![
                f("tomcatHome", "Tomcat installation directory").req().dir(),
                f("tomcatBase", "Tomcat base directory").dir().ph("IDE-managed isolated base directory"),
                f("deployment", "Deployment").select(DEPLOYMENTS),
                f("deploymentPath", "Deployment path").req().file().when(|pp| matches!(p(pp, "deployment"), "war" | "directory")),
                f("contextPath", "Context path").ph("/artifact-name"),
                f("contextDescriptor", "Context descriptor").file().ph("META-INF/context.xml from application"),
                f("deployTomcatApps", "Deploy applications configured in Tomcat instance").check(),
                f("openBrowser", "Open browser after launch").check(),
                f("browserUrl", "Browser URL").ph("Server URL from the HTTP port and context path").when(|pp| on(pp, "openBrowser")),
                f("jre", "JRE").dir().ph("Project JDK"),
                f("vmOptions", "VM options").area(),
                f("httpPort", "HTTP port").req(),
                f("httpsPort", "HTTPS port").ph("8443"),
                f("jmxPort", "JMX port").ph("1099"),
                f("ajpPort", "AJP port").ph("8009"),
                f("shutdownPort", "Shutdown port").ph("8005"),
                f("buildArtifact", "Before launch: build the artifact").check().when(|pp| matches!(p(pp, "deployment"), "artifact" | "")),
            ],
            command_line: |_| line("catalina", vec!["run".into()]),
            params_from: |_| None,
            owns_cwd: false,
            debug_adapter: Some("java-debug"),
        },
        // ---------------------------------------------------------- web / mobile / games
        RunType {
            id: "cypress",
            label: "Cypress",
            icon: "javascript",
            group: None,
            description: "Run Cypress tests",
            defaults: || params(&[("testingType", "e2e")]),
            fields: vec![
                f("packageDir", "Cypress project directory").dir().ph("Project root"),
                f("testingType", "Testing type").select(CYPRESS_TYPES),
                f("browser", "Browser").ph("Electron").hint("Passed as --browser: a browser name or the path to its executable"),
                f("spec", "Specs").ph("e.g. cypress/e2e/**/*.cy.ts").hint("Passed as --spec: files or globs, comma separated; empty runs every spec"),
                f("options", "Cypress options").ph("e.g. --headed --config video=true"),
            ],
            command_line: |pp| {
                let mut a = vec!["cypress".to_string(), "run".to_string()];
                if p(pp, "testingType") == "component" {
                    a.push("--component".into());
                }
                a.extend(opt(t(pp, "browser"), "--browser"));
                a.extend(opt(t(pp, "spec"), "--spec"));
                a.extend(parse_args(p(pp, "options")));
                line_in(if cfg!(windows) { "npx.cmd" } else { "npx" }, a, t(pp, "packageDir"))
            },
            params_from: |c| {
                if command_name(&c.command) != "npx" || c.args.first().is_none_or(|a| a != "cypress") || c.args.get(1).is_none_or(|a| a != "run") {
                    return None;
                }
                let mut rest = c.args[2..].to_vec();
                let mut take = |flags: &[&str]| -> String {
                    match rest.iter().position(|a| flags.contains(&a.as_str())) {
                        Some(i) if i + 1 < rest.len() => rest.drain(i..i + 2).nth(1).unwrap_or_default(),
                        _ => String::new(),
                    }
                };
                let browser = take(&["--browser", "-b"]);
                let spec = take(&["--spec", "-s"]);
                let component = rest.iter().any(|a| a == "--component");
                rest.retain(|a| a != "--component" && a != "--e2e");
                Some(params(&[
                    ("packageDir", &dir_of(c)),
                    ("testingType", if component { "component" } else { "e2e" }),
                    ("browser", &browser),
                    ("spec", &spec),
                    ("options", &format_args(&rest)),
                ]))
            },
            owns_cwd: true,
            debug_adapter: None,
        },
        RunType {
            id: "flutter",
            label: "Flutter",
            icon: "flutter",
            group: None,
            description: "Run a Flutter app on a device",
            defaults: || params(&[("entry", "lib/main.dart")]),
            fields: vec![
                f("entry", "Dart entrypoint").file().ph("lib/main.dart"),
                f("device", "Device").ph("The device selected in the toolbar").hint("A device id pins this configuration to that device"),
                f("mode", "Build mode").select(FLUTTER_MODES),
                f("flavor", "Build flavor").ph("e.g. dev"),
                f("arguments", "Additional run args").args().ph("e.g. --dart-define=KEY=value"),
                f("attachArgs", "Additional attach args").hint("Passed to flutter attach by Flutter Attach"),
            ],
            command_line: |pp| {
                let entry = if t(pp, "entry").is_empty() { "lib/main.dart" } else { t(pp, "entry") };
                let mut a = vec!["run".to_string(), "-t".to_string(), entry.to_string()];
                a.extend(opt(t(pp, "device"), "-d"));
                if matches!(p(pp, "mode"), "profile" | "release") {
                    a.push(format!("--{}", p(pp, "mode")));
                }
                if !t(pp, "flavor").is_empty() {
                    a.push(format!("--flavor={}", t(pp, "flavor")));
                }
                a.extend(parse_args(p(pp, "arguments")));
                let exe = if !t(pp, "executable").is_empty() { t(pp, "executable") } else if cfg!(windows) { "flutter.bat" } else { "flutter" };
                line(exe, a)
            },
            params_from: |c| {
                if command_name(&c.command) != "flutter" || c.args.first().is_none_or(|a| a != "run") {
                    return None;
                }
                let mut entry = "lib/main.dart".to_string();
                let (mut device, mut mode, mut flavor, mut other) = (String::new(), String::new(), String::new(), vec![]);
                let mut it = c.args[1..].iter();
                while let Some(a) = it.next() {
                    match a.as_str() {
                        "-t" | "--target" => entry = it.next().cloned().unwrap_or_default(),
                        "-d" | "--device-id" => device = it.next().cloned().unwrap_or_default(),
                        "--debug" => mode.clear(),
                        "--profile" | "--release" => mode = a[2..].into(),
                        "--flavor" => flavor = it.next().cloned().unwrap_or_default(),
                        s if s.starts_with("--flavor=") => flavor = s["--flavor=".len()..].into(),
                        s => other.push(s.to_string()),
                    }
                }
                Some(params(&[("entry", &entry), ("device", &device), ("mode", &mode), ("flavor", &flavor), ("arguments", &format_args(&other))]))
            },
            owns_cwd: false,
            debug_adapter: None,
        },
        RunType {
            id: "godot",
            label: "Godot",
            icon: "godot",
            group: None,
            description: "Run a Godot project's main scene or a chosen scene",
            defaults: no_defaults,
            fields: vec![
                f("projectDir", "Project directory").dir().ph("Project root (holds project.godot)"),
                f("scene", "Scene").ph("Main scene").hint("e.g. res://levels/level_1.tscn; empty runs the project's main scene"),
                f("arguments", "Arguments").args().ph("Godot command line options, e.g. --debug-collisions"),
            ],
            command_line: |pp| {
                let mut a = vec!["--path".to_string(), ".".to_string()];
                if !t(pp, "scene").is_empty() {
                    a.push(t(pp, "scene").into());
                }
                a.extend(parse_args(p(pp, "arguments")));
                line_in(if t(pp, "executable").is_empty() { "godot" } else { t(pp, "executable") }, a, t(pp, "projectDir"))
            },
            params_from: |c| {
                let name = command_name(&c.command).to_ascii_lowercase();
                if !name.starts_with("godot") {
                    return None;
                }
                let mut rest = c.args.clone();
                if let Some(i) = rest.iter().position(|a| a == "--path") {
                    rest.drain(i..(i + 2).min(rest.len()));
                }
                let is_scene = |a: &String| a.ends_with(".tscn") || a.ends_with(".scn");
                let scene = rest.iter().find(|a| is_scene(a)).cloned().unwrap_or_default();
                rest.retain(|a| *a != scene);
                Some(params(&[("projectDir", &dir_of(c)), ("scene", &scene), ("arguments", &format_args(&rest)), ("executable", if c.command != "godot" { &c.command } else { "" })]))
            },
            owns_cwd: true,
            debug_adapter: Some("godot"),
        },
        RunType {
            id: "unreal",
            label: "Unreal Engine",
            icon: "cpp",
            group: Some("Unreal"),
            description: "Open an Unreal Engine project in the editor, or in game mode",
            defaults: no_defaults,
            fields: vec![f("project", "Project").req().file().ph("…/Game.uproject"), f("arguments", "Arguments").args().ph("e.g. -game")],
            command_line: |pp| {
                let mut a = vec![t(pp, "project").to_string()];
                a.extend(parse_args(p(pp, "arguments")));
                line(if t(pp, "executable").is_empty() { "UnrealEditor.exe" } else { t(pp, "executable") }, a)
            },
            params_from: |c| {
                let project = c.args.iter().find(|a| !a.starts_with('-') && a.to_ascii_lowercase().ends_with(".uproject"))?;
                let rest: Vec<String> = c.args.iter().filter(|a| *a != project).cloned().collect();
                Some(params(&[("project", project), ("arguments", &format_args(&rest))]))
            },
            owns_cwd: false,
            debug_adapter: Some("lldb"),
        },
        RunType {
            id: "unity-editor",
            label: "Unity Editor",
            icon: "attach",
            group: None,
            description: "Attach the debugger to the Unity Editor",
            defaults: no_defaults,
            fields: vec![],
            command_line: |_| None,
            params_from: |_| None,
            owns_cwd: true,
            debug_adapter: Some("unity"),
        },
        RunType {
            id: "xcode",
            label: "Xcode App",
            icon: "swift",
            group: None,
            description: "Build an Xcode scheme and run it on the iOS Simulator, a connected device or the Mac",
            defaults: no_defaults,
            fields: vec![
                f("container", "Project or workspace").req().dir().ph("App.xcodeproj"),
                f("scheme", "Scheme").req(),
                f("configuration", "Build configuration").ph("The scheme's"),
                f("simulator", "Simulator or device").ph("A booted simulator, else the newest iPhone"),
                f("arguments", "Launch arguments"),
            ],
            command_line: |pp| {
                let container = t(pp, "container");
                if container.is_empty() || t(pp, "scheme").is_empty() {
                    return None;
                }
                let flag = if container.ends_with(".xcworkspace") { "-workspace" } else { "-project" };
                let mut a = vec![flag.to_string(), container.to_string(), "-scheme".into(), t(pp, "scheme").into()];
                a.extend(opt(t(pp, "configuration"), "-configuration"));
                line("xcodebuild", a)
            },
            params_from: |_| None,
            owns_cwd: false,
            debug_adapter: Some("lldb"),
        },
        // ---------------------------------------------------------- attach (Debug only)
        attach(
            "remote-jvm",
            "Remote JVM Debug",
            "attach",
            "Attach the debugger to a JVM started with a JDWP agent, here or on another machine",
            || params(&[("mode", "attach"), ("host", "localhost"), ("port", "5005"), ("jdk", "9")]),
            vec![
                f("mode", "Debugger mode").select(JDWP_MODES),
                host_field(),
                port_field(),
                f("jdk", "JDK version of the remote JVM").select(JDKS),
                out("args", "Command line arguments for remote JVM", "jdwp").hint("Add to the remote JVM's command line (or JAVA_TOOL_OPTIONS)"),
                f("module", "Use module classpath").dir().ph("Project root").hint("Module directory whose sources the debugger shows"),
            ],
            "java-debug",
        ),
        attach(
            "go-remote",
            "Go Remote",
            "go",
            "Attach to a Delve server (dlv --headless) here or on another machine",
            || params(&[("host", "localhost"), ("port", "2345")]),
            vec![
                host_field(),
                port_field(),
                out("hint", "Start the remote side with", "delve").hint("Delve 1.7.3 or later; dlv exec ./app or dlv attach <pid> take the same flags"),
                local_root(),
                remote_root("e.g. /go/src/app"),
            ],
            "delve",
        ),
        attach(
            "python-remote",
            "Python Remote Debug (debugpy)",
            "python",
            "Attach to a Python process listening with debugpy here or on another machine",
            || params(&[("host", "localhost"), ("port", "5678")]),
            vec![
                host_field(),
                port_field(),
                out("hint", "Start the remote side with", "debugpy").hint("pip install debugpy on the remote machine"),
                local_root(),
                remote_root("e.g. /app"),
            ],
            "debugpy",
        ),
        attach(
            "python-debug-server",
            "Python Debug Server",
            "python",
            "Listen for a Python program that connects to the debugger with debugpy.connect",
            || params(&[("host", "localhost"), ("port", "5678")]),
            vec![
                f("host", "IDE host name").req().hint(
                    "The address the program connects to. For a loopback host (localhost, 127.x, ::1) the IDE listens on loopback only; for any other host it listens on all network interfaces, where anyone who reaches the port can connect",
                ),
                port_field(),
                out("hint", "Add to the program", "debugpyConnect").hint("pip install debugpy where the program runs, the same version as the IDE's debugger"),
                local_root(),
                remote_root("e.g. /app"),
            ],
            "debugpy",
        ),
        attach(
            "node-remote",
            "Attach to Node.js",
            "javascript",
            "Attach to a Node.js process started with --inspect here or on another machine",
            || params(&[("host", "localhost"), ("port", "9229")]),
            vec![
                host_field(),
                port_field(),
                out("hint", "Start the remote side with", "node"),
                f("restart", "Reconnect automatically")
                    .check()
                    .hint("When the process restarts (nodemon, node --watch, tsx watch), attach to it again with the same breakpoints"),
                local_root(),
                remote_root("e.g. /usr/src/app"),
            ],
            "js-debug",
        ),
        attach(
            "php-remote",
            "PHP Remote Debug (Xdebug)",
            "php",
            "Listen for Xdebug connections: debug PHP requests served elsewhere (php-fpm, a container)",
            || params(&[("port", "9003")]),
            vec![
                port_field(),
                out("hint", "Start the remote side with", "xdebug").hint(
                    "For web requests: the XDEBUG_SESSION cookie or query parameter; point xdebug.client_host at this machine when PHP runs in a container",
                ),
                local_root(),
                remote_root("e.g. /var/www/html"),
            ],
            "php-debug",
        ),
        attach(
            "godot-attach",
            "Attach to Godot",
            "godot",
            "Debug the game the Godot editor is running, through the editor's debug adapter",
            || params(&[("host", "localhost"), ("port", "6006")]),
            vec![host_field(), port_field(), out("hint", "Before attaching", "godot")],
            "godot",
        ),
        attach(
            "js-browser",
            "JavaScript Debug",
            "chrome",
            "Open a page in Chrome or Edge and debug its JavaScript and TypeScript",
            || params(&[("url", "http://localhost:5173"), ("browser", "chrome")]),
            vec![
                f("url", "URL").req().hint("Start the page's server first, e.g. the dev script of package.json"),
                f("browser", "Browser").select(BROWSERS),
                f("webRoot", "Web root").dir().ph("Project root").hint("Folder whose files the URL serves"),
            ],
            "js-debug",
        ),
    ]
}

/// The newest installed Unreal Editor (Epic Games launcher installs), for the bare `UnrealEditor.exe`.
pub fn find_unreal_editor() -> Option<std::path::PathBuf> {
    let roots = [std::env::var_os("ProgramFiles"), std::env::var_os("ProgramW6432")];
    let mut found: Vec<std::path::PathBuf> = roots
        .into_iter()
        .flatten()
        .map(|r| std::path::PathBuf::from(r).join("Epic Games"))
        .filter_map(|d| std::fs::read_dir(d).ok())
        .flat_map(|rd| rd.flatten().map(|e| e.path()))
        .filter(|p| p.file_name().is_some_and(|n| n.to_string_lossy().starts_with("UE_")))
        .map(|p| p.join("Engine/Binaries/Win64/UnrealEditor.exe"))
        .filter(|p| p.is_file())
        .collect();
    found.sort();
    found.pop()
}

/// `http(s)://` or `file://` URL of a JavaScript Debug configuration (a bare host gets `http://`).
pub fn browser_url(v: &str) -> Option<String> {
    let v = v.trim();
    if v.is_empty() {
        return None;
    }
    let url = if v.contains("://") { v.to_string() } else { format!("http://{v}") };
    let lower = url.to_ascii_lowercase();
    (lower.starts_with("http://") || lower.starts_with("https://") || lower.starts_with("file://")).then_some(url)
}

/// What a field check reports for the values (beyond Required), like OpenIDEA's `validate`.
pub fn validate(kind: &str, pp: &Params) -> Option<String> {
    let port_ok = |k: &str| p(pp, k).trim().is_empty() || parse_port(p(pp, k)).is_some();
    if debug_only(kind) && kind != "js-browser" && kind != "unity-editor" && parse_port(p(pp, "port")).is_none() {
        return Some("Port must be a number from 1 to 65535".into());
    }
    match kind {
        "js-browser" if browser_url(p(pp, "url")).is_none() => Some("Enter an http, https or file URL".into()),
        "tomcat" => {
            if parse_port(p(pp, "httpPort")).is_none() {
                return Some("HTTP port must be between 1 and 65535".into());
            }
            for (k, l) in [("httpsPort", "HTTPS port"), ("jmxPort", "JMX port"), ("ajpPort", "AJP port"), ("shutdownPort", "Shutdown port")] {
                if !port_ok(k) {
                    return Some(format!("{l} must be between 1 and 65535"));
                }
            }
            let ctx = t(pp, "contextPath");
            if !ctx.is_empty() && ctx != "/" && (!ctx.starts_with('/') || ctx.ends_with('/') || ctx.contains(char::is_whitespace)) {
                return Some("Enter / or a context path such as /app".into());
            }
            None
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pp(kv: &[(&str, &str)]) -> Params {
        params(kv)
    }

    #[test]
    fn every_openidea_type_is_registered() {
        let ids: Vec<&str> = all().iter().map(|t| t.id).collect();
        for id in [
            "dotnet", "application", "godot-attach", "node-remote", "bun", "celery", "compound", "cypress", "django-test",
            "docker-compose", "docker-image", "dockerfile", "dotnet-test", "fastapi", "flask", "flutter", "go", "go-remote",
            "go-test", "godot", "gradle", "jar-application", "js-browser", "junit", "maven", "node", "npm", "php-remote",
            "phpunit", "program", "pytest", "python", "python-debug-server", "doctest", "python-remote", "unittest", "rake",
            "remote-jvm", "rspec", "ruby", "shell", "spring-boot", "tomcat", "unity-editor", "unreal", "xcode",
        ] {
            assert!(ids.contains(&id), "missing {id}");
        }
        assert_eq!(ids.contains(&"swiftpm"), cfg!(target_os = "macos"));
        assert_eq!(ids.len(), 46 + usize::from(cfg!(target_os = "macos")));
    }

    #[test]
    fn java_application_round_trips() {
        let t = by_id("spring-boot").unwrap();
        let v = pp(&[("mainClass", "com.acme.App"), ("vmOptions", "-Xmx1g"), ("programArgs", "--a b"), ("activeProfiles", "dev"), ("classpath", CLASSPATH)]);
        let l = (t.command_line)(&v).unwrap();
        assert_eq!(l.command, "java");
        assert_eq!(l.args, ["-Xmx1g", "-cp", CLASSPATH, "com.acme.App", "--spring.profiles.active=dev", "--a", "b"]);
        let c = RunConfig {
            id: "x".into(),
            name: "x".into(),
            kind: "spring-boot".into(),
            command: l.command,
            args: l.args,
            cwd: None,
            env: Default::default(),
            detected: false,
            is_test: false,
            debug_adapter: None,
            allow_parallel: false,
            extras: Default::default(),
        };
        let back = (t.params_from)(&c).unwrap();
        assert_eq!(back["mainClass"], "com.acme.App");
        assert_eq!(back["activeProfiles"], "dev");
        assert_eq!(back["programArgs"], "--a b");
    }

    #[test]
    fn junit_maps_to_maven_and_gradle() {
        let dir = std::env::temp_dir().join(format!("osiris-junit-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let l = junit_line(&pp(&[("testKind", "method"), ("className", "a.BTest"), ("methodName", "m"), ("vmOptions", "-Dx=1")])).unwrap();
        assert!(junit_build_command(&dir, &l.args).is_err());
        std::fs::write(dir.join("pom.xml"), "<project/>").unwrap();
        let (cmd, args) = junit_build_command(&dir, &l.args).unwrap();
        assert_eq!(cmd, "mvn");
        assert_eq!(args, ["test", "-Dtest=a.BTest#m", "-Dsurefire.failIfNoSpecifiedTests=false", "-DargLine=-Dx=1"]);
        std::fs::remove_file(dir.join("pom.xml")).unwrap();
        std::fs::write(dir.join("build.gradle"), "").unwrap();
        let l = junit_line(&pp(&[("testKind", "package"), ("packageName", "a.b")])).unwrap();
        let (cmd, args) = junit_build_command(&dir, &l.args).unwrap();
        assert_eq!(cmd, "gradle");
        assert_eq!(args, ["test", "--tests", "a.b.*"]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn remote_hints_match_openidea() {
        assert_eq!(output("jdwp", &pp(&[("port", "5005")])), "-agentlib:jdwp=transport=dt_socket,server=y,suspend=n,address=*:5005");
        assert_eq!(
            output("jdwp", &pp(&[("mode", "listen"), ("host", "h"), ("port", "6000"), ("jdk", "1.4")])),
            "-Xdebug -Xrunjdwp:transport=dt_socket,server=n,address=h:6000,suspend=y"
        );
        assert_eq!(output("delve", &pp(&[])), "dlv debug --headless --listen=:2345 --api-version=2 --accept-multiclient");
        assert_eq!(output("node", &pp(&[("restart", "true"), ("port", "9230")])), "nodemon --inspect=0.0.0.0:9230 app.js");
        assert!(output("debugpyConnect", &pp(&[("host", "::1")])).contains("(\"127.0.0.1\", 5678)"));
        assert_eq!(validate("go-remote", &pp(&[("port", "70000")])).as_deref(), Some("Port must be a number from 1 to 65535"));
        assert_eq!(validate("go-remote", &pp(&[("port", "2345")])), None);
        assert_eq!(validate("js-browser", &pp(&[("url", "localhost:3000")])), None);
        assert!(validate("js-browser", &pp(&[("url", "ftp://x")])).is_some());
    }

    #[test]
    fn cypress_flutter_godot_lines() {
        let c = (by_id("cypress").unwrap().command_line)(&pp(&[("testingType", "component"), ("browser", "chrome"), ("spec", "a.cy.ts")])).unwrap();
        assert_eq!(c.args, ["cypress", "run", "--component", "--browser", "chrome", "--spec", "a.cy.ts"]);
        let f = (by_id("flutter").unwrap().command_line)(&pp(&[("mode", "release"), ("flavor", "dev"), ("device", "emulator-5554")])).unwrap();
        assert_eq!(f.args, ["run", "-t", "lib/main.dart", "-d", "emulator-5554", "--release", "--flavor=dev"]);
        let g = (by_id("godot").unwrap().command_line)(&pp(&[("scene", "res://a.tscn")])).unwrap();
        assert_eq!((g.command.as_str(), g.args), ("godot", vec!["--path".to_string(), ".".into(), "res://a.tscn".into()]));
    }
}
