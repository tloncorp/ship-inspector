//! A native inspector for a running Urbit ship, in the manner of Finder.

mod aura;
mod bridge;
mod chat;
mod docs;
mod fonts;
mod icons;
mod key;
mod model;
mod noun;
mod probe;
mod settings;
mod ship;
mod ui;
mod verb;
mod wine;

use std::io::Write;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use std::time::{Duration, Instant};

use model::{Conn, Model};
use settings::Settings;

const USAGE: &str = "\
Ship Inspector: browse a running Urbit ship's agents and vanes.

USAGE:
    ship-inspector [--url URL] [--code CODE] [OPTIONS]

OPTIONS:
    --url URL        The ship's web address (default http://localhost:8080,
                     or $SHIP_URL)
    --code CODE      The ship's +code (or $SHIP_CODE). Without it the window
                     asks for it.
    --insecure       Accept a TLS certificate that cannot be verified
    --select PATH    Open at a place, then rows by name, separated by '|',
                     e.g. 'Apps|groups|State'
    --dump           Print the columns at --select as text and exit; no window
    --query HOON     With --dump: evaluate HOON against the selected app's state
    --then A|B|C     With --dump: after --query, open these rows of its result
    --more           With --dump: also fetch the next page of the last column
    --act            With --dump: carry out the selected row's action
    --refresh        With --dump: refresh before printing; rows that changed are marked
                     (Kill Thread, Clear Cache Entry)
    --theme THEME    light or dark (default: follow the system)
    --size WxH       Window size in points (default 1180x700)
    --filter TEXT    Start with the filter field set
    --no-inspector   Start with the inspector pane hidden
    --no-docs        Start with the documentation panel closed; closed, it
                     asks docs.urbit.org for nothing
    --ask TEXT       Put a question about the selection to the assistant: the
                     window opens the chat with it; with --dump the answer
                     is printed. Given again, it asks a follow-up.
    --tool NAME ARGS With --dump: use one of the assistant's tools (look, find,
                     tally) with ARGS, its arguments as JSON, and print what
                     the assistant would be told. Nothing else is printed.
    --screenshot F   Save a PNG of the window to F once it has loaded, and
                     the assistant has answered, and exit
    --wait SECONDS   With --screenshot: wait this long after loading first
    --click X,Y      With --screenshot: click this point of the window first
    --type TEXT      With --screenshot: type this where the cursor is and
                     press Return. Clicks and typing happen in the order
                     given, each once the window has come to rest.
    --impatient      With --screenshot: do not wait for the assistant to
                     finish an answer before clicking, typing or the picture
    --mcp SOCKET     Serve the assistant's tools to a command-line assistant
                     over standard input and output, passing each call to the
                     inspector listening at SOCKET. The inspector starts this
                     itself; it is not for use by hand.
    -h, --help       Show this help
";

#[derive(Default)]
pub struct Options {
    pub url: Option<String>,
    pub code: Option<String>,
    pub insecure: bool,
    pub select: Vec<String>,
    pub dump: bool,
    pub query: Option<String>,
    pub then: Vec<String>,
    pub more: bool,
    pub act: bool,
    pub refresh: usize,
    pub theme: Option<String>,
    pub size: Option<(f32, f32)>,
    pub filter: Option<String>,
    pub no_inspector: bool,
    pub no_docs: bool,
    pub ask: Vec<String>,
    pub tool: Option<(String, String)>,
    pub screenshot: Option<String>,
    pub wait: f32,
    pub acts: Vec<Act>,
    pub impatient: bool,
}

/// Something done to the window before its picture is taken.
#[derive(Clone)]
pub enum Act {
    Click(f32, f32),
    Type(String),
}

fn options() -> Result<Options, String> {
    let mut options = Options {
        url: std::env::var("SHIP_URL").ok(),
        code: std::env::var("SHIP_CODE").ok(),
        ..Options::default()
    };
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        let mut value = |name: &str| args.next().ok_or(format!("{name} needs a value"));
        match arg.as_str() {
            "--url" => options.url = Some(value("--url")?),
            "--code" => options.code = Some(value("--code")?),
            "--insecure" => options.insecure = true,
            "--select" => {
                options.select = value("--select")?.split('|').map(str::to_string).collect()
            }
            "--dump" => options.dump = true,
            "--query" => options.query = Some(value("--query")?),
            "--then" => options.then = value("--then")?.split('|').map(str::to_string).collect(),
            "--more" => options.more = true,
            "--act" => options.act = true,
            "--refresh" => options.refresh += 1,
            "--theme" => options.theme = Some(value("--theme")?),
            "--size" => {
                let size = value("--size")?;
                let parsed = size
                    .split_once('x')
                    .and_then(|(w, h)| Some((w.parse().ok()?, h.parse().ok()?)));
                options.size =
                    Some(parsed.ok_or(format!("--size wants WIDTHxHEIGHT, not {size}"))?);
            }
            "--filter" => options.filter = Some(value("--filter")?),
            "--no-inspector" => options.no_inspector = true,
            "--no-docs" => options.no_docs = true,
            "--ask" => options.ask.push(value("--ask")?),
            "--tool" => options.tool = Some((value("--tool")?, value("--tool")?)),
            "--screenshot" => options.screenshot = Some(value("--screenshot")?),
            "--wait" => {
                options.wait = value("--wait")?
                    .parse()
                    .map_err(|_| "--wait wants seconds")?
            }
            "--click" => {
                let point = value("--click")?;
                let parsed = point
                    .split_once(',')
                    .and_then(|(x, y)| Some((x.parse().ok()?, y.parse().ok()?)));
                let (x, y) = parsed.ok_or(format!("--click wants X,Y, not {point}"))?;
                options.acts.push(Act::Click(x, y));
            }
            "--type" => options.acts.push(Act::Type(value("--type")?)),
            "--impatient" => options.impatient = true,
            "-h" | "--help" => {
                print!("{USAGE}");
                std::process::exit(0);
            }
            other => return Err(format!("unknown option {other}\n\n{USAGE}")),
        }
    }
    Ok(options)
}

/// Wait until nothing is loading, or give up.
fn settle(model: &mut Model) -> Result<(), String> {
    let deadline = Instant::now() + Duration::from_secs(120);
    while model.busy() {
        if Instant::now() > deadline {
            return Err("timed out waiting for the ship".into());
        }
        model.pump_wait(Duration::from_millis(200));
    }
    Ok(())
}

fn dump(options: &Options) -> Result<(), String> {
    let url = options
        .url
        .clone()
        .unwrap_or_else(|| "http://localhost:8080".into());
    let code = options
        .code
        .clone()
        .ok_or("--dump needs --code or $SHIP_CODE")?;
    if let Some((name, arguments)) = &options.tool {
        let login = chat::Login {
            url,
            code,
            insecure: options.insecure,
        };
        // A tool that cannot do as asked says why, and that is its answer.
        let said = chat::try_tool(login, name, arguments).unwrap_or_else(|why| why);
        println!("{}", said.trim_end());
        return Ok(());
    }
    let mut model = Model::new(Arc::new(|| {}));
    model.connect(&url, &code, options.insecure);
    settle(&mut model)?;
    if let Conn::Offline(err) = &model.conn {
        return Err(err.clone().unwrap_or_else(|| "could not connect".into()));
    }
    if let Some((place, names)) = options.select.split_first() {
        let place = model
            .place_named(place)
            .ok_or(format!("no place called {place}"))?;
        model.go(place, names.to_vec());
        settle(&mut model)?;
    }
    if let Some(query) = &options.query {
        model.run_query(model.selected(), query);
        settle(&mut model)?;
    }
    if !options.then.is_empty() {
        model.descend(options.then.clone());
        settle(&mut model)?;
    }
    if options.more {
        let parent = model.column_parent(model.columns() - 1);
        model.load_more(parent);
        settle(&mut model)?;
    }
    if options.act {
        model.act(model.selected());
        settle(&mut model)?;
    }
    for _ in 0..options.refresh {
        model.refresh(false);
        settle(&mut model)?;
    }
    print!("{}", model.dump());
    for topic in model.topics() {
        let section = topic.section.map(|s| format!("#{s}")).unwrap_or_default();
        println!("   docs: {}{section}", topic.page);
    }
    model.shutdown();
    if let Some((notice, _)) = &model.notice {
        println!("   notice: {notice}");
    }
    if !options.ask.is_empty() {
        let login = chat::Login {
            url,
            code,
            insecure: options.insecure,
        };
        ask(&model, login, &options.ask)?;
    }
    Ok(())
}

/// Put questions about the selection to the assistant, one after another,
/// and print the answers as they arrive.
fn ask(model: &Model, login: chat::Login, questions: &[String]) -> Result<(), String> {
    let settings = Settings::load();
    let key = settings.api_key().ok_or(
        "--ask needs an OpenRouter key: set one in the window's settings, or in $OPENROUTER_API_KEY",
    )?;
    let ship = match &model.conn {
        Conn::Online { name, .. } => format!("~{name}"),
        _ => String::new(),
    };
    let assistant = chat::Assistant::new(Arc::new(|| {}));
    let mut talk = chat::Conversation::default();
    let mut tools = true;
    for (id, text) in questions.iter().enumerate() {
        assistant.ask(chat::Ask {
            id: id as u64,
            provider: settings.provider,
            key: key.clone(),
            base: settings.base().to_string(),
            model: settings.model.clone(),
            messages: talk.ask(&ship, chat::snapshot(model), None, text),
            tools,
            own: settings.own_folder(),
            login: login.clone(),
            stop: Arc::new(AtomicBool::new(false)),
        });
        println!("── {} answers: {text}", settings.provider.name());
        loop {
            match assistant.wait(Duration::from_secs(600)) {
                Some((_, chat::Event::Text(text))) => {
                    print!("{text}");
                    let _ = std::io::stdout().flush();
                }
                Some((_, chat::Event::Look(verb, path))) => {
                    println!("\n   [{} {}]", verb.to_lowercase(), path.join(" › "));
                }
                Some((_, chat::Event::Blind)) => {
                    println!("   [this model cannot read the ship]");
                    tools = false;
                }
                Some((_, chat::Event::Done { messages, cost })) => {
                    println!();
                    if let Some(cost) = cost {
                        println!("   cost: ${cost:.4}");
                    }
                    talk.answered(messages);
                    break;
                }
                Some((_, chat::Event::Failed(err))) => return Err(err),
                None => return Err("the assistant went quiet".into()),
            }
        }
    }
    Ok(())
}

fn main() {
    // Started by a command-line assistant, to reach the inspector that is
    // running: no window, and no ship of its own.
    let mut args = std::env::args().skip(1);
    if args.next().as_deref() == Some("--mcp") {
        let served = match args.next() {
            Some(socket) => bridge::serve(&socket, &chat::tools()),
            None => Err("--mcp needs a socket".into()),
        };
        if let Err(err) = served {
            eprintln!("{err}");
            std::process::exit(1);
        }
        return;
    }
    let options = match options() {
        Ok(options) => options,
        Err(err) => {
            eprintln!("{err}");
            std::process::exit(2);
        }
    };
    let outcome = if options.dump {
        dump(&options)
    } else {
        ui::run(options)
    };
    if let Err(err) = outcome {
        eprintln!("{err}");
        std::process::exit(1);
    }
}
