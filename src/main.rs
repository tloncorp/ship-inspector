//! A native inspector for a running Urbit ship, in the manner of Finder.

mod aura;
mod docs;
mod icons;
mod model;
mod noun;
mod probe;
mod ship;
mod ui;
mod verb;
mod wine;

use std::sync::Arc;
use std::time::{Duration, Instant};

use model::{Conn, Model};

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
    --more           With --dump: also fetch the next page of the last column
    --act            With --dump: carry out the selected row's action
                     (Kill Thread, Clear Cache Entry)
    --theme THEME    light or dark (default: follow the system)
    --size WxH       Window size in points (default 1180x700)
    --filter TEXT    Start with the filter field set
    --no-inspector   Start with the inspector pane hidden
    --no-docs        Start with the documentation panel closed; closed, it
                     asks docs.urbit.org for nothing
    --screenshot F   Save a PNG of the window to F once it has loaded, and exit
    --wait SECONDS   With --screenshot: wait this long after loading first
    --click X,Y      With --screenshot: click this point of the window first;
                     may be given several times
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
    pub more: bool,
    pub act: bool,
    pub theme: Option<String>,
    pub size: Option<(f32, f32)>,
    pub filter: Option<String>,
    pub no_inspector: bool,
    pub no_docs: bool,
    pub screenshot: Option<String>,
    pub wait: f32,
    pub clicks: Vec<(f32, f32)>,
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
            "--more" => options.more = true,
            "--act" => options.act = true,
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
                options
                    .clicks
                    .push(parsed.ok_or(format!("--click wants X,Y, not {point}"))?);
            }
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
    if options.more {
        let parent = model.column_parent(model.columns() - 1);
        model.load_more(parent);
        settle(&mut model)?;
    }
    if options.act {
        model.act(model.selected());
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
    Ok(())
}

fn main() {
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
