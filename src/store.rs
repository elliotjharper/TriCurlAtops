use std::{
    cmp::Ordering,
    collections::{HashMap, HashSet},
    fs, io,
    iter::Peekable,
    path::{Path, PathBuf},
    rc::Rc,
    time::SystemTime,
};

use serde::{Serialize, de::DeserializeOwned};
use serde_yaml_ng as yaml;
use unicode_normalization::UnicodeNormalization;

use crate::model::{Auth, Environment, Environments, FolderSettings, Marker, Pair, RequestDefinition, RequestRow, Res, Tree};

const FORMAT_VERSION: u32 = 1;
const FOLDER_FILE: &str = "_folder.yaml";

/// Moves a file or folder to the Recycle Bin.
pub type Trash = Rc<dyn Fn(&Path) -> Res<()>>;

pub fn at(path: &Path) -> impl Fn(io::Error) -> String + '_ {
    move |error| format!("{}: {error}", path.display())
}

fn parse<T: DeserializeOwned>(text: &str) -> Res<T> {
    yaml::from_str(text).or_else(|error| {
        // A file that is empty or holds only comments has every value at its default.
        let empty = matches!(yaml::from_str::<yaml::Value>(text), Ok(yaml::Value::Null)) || text.trim().is_empty();
        let defaults = empty.then(|| yaml::from_str("{}").ok()).flatten();
        defaults.ok_or_else(|| error.to_string())
    })
}

fn read<T: DeserializeOwned>(file: &Path) -> Res<T> {
    parse(&fs::read_to_string(file).map_err(at(file))?)
}

fn to_yaml(value: &impl Serialize) -> Res<String> {
    yaml::to_string(value).map_err(|e| e.to_string())
}

// A rename is atomic, so a crash cannot leave a half-written file.
pub fn write_file(file: &Path, text: &str) -> Res<()> {
    let mut temporary = file.as_os_str().to_owned();
    temporary.push(format!(".{}.tmp", std::process::id()));
    let temporary = PathBuf::from(temporary);
    fs::write(&temporary, text).map_err(at(file))?;
    fs::rename(&temporary, file).map_err(|error| {
        let _ = fs::remove_file(&temporary);
        at(file)(error)
    })
}

/// Windows refuses these names whatever the extension.
fn is_reserved(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    let numbered = |prefix| name.strip_prefix(prefix).is_some_and(|n: &str| n.len() == 1 && n.as_bytes()[0].is_ascii_digit());
    ["con", "prn", "aux", "nul"].contains(&name.as_str()) || numbered("com") || numbered("lpt")
}

pub fn slug(text: &str) -> String {
    let mut base = String::new();
    for c in text.nfkd().flat_map(char::to_lowercase) {
        match c {
            c if c.is_ascii_alphanumeric() => base.push(c),
            // Accents become separate marks above, and dropping them keeps the letter in its word.
            '\u{300}'..='\u{36f}' => {}
            _ if !base.ends_with('-') => base.push('-'),
            _ => {}
        }
    }
    let base: String = base.trim_matches('-').chars().take(60).collect();
    let base = base.trim_end_matches('-');
    match base {
        "" => "request".into(),
        name if is_reserved(name) => format!("{name}-request"),
        name => name.into(),
    }
}

pub fn folder_name(text: &str) -> Res<String> {
    let spaced: String = text.chars().map(|c| if "<>:\"/\\|?*".contains(c) || c.is_control() { ' ' } else { c }).collect();
    let name = spaced.split_whitespace().collect::<Vec<_>>().join(" ");
    let name = name.trim_start_matches(['.', '_']).trim_end_matches(['.', ' ']).trim_start();
    match name {
        "" => Err("A folder needs a name.".into()),
        name if is_reserved(name) => Ok(format!("{name} folder")),
        name => Ok(name.into()),
    }
}

/// Takes the number at the front, without its leading zeros.
fn digits(from: &mut Peekable<impl Iterator<Item = char>>) -> String {
    let mut out = String::new();
    while let Some(digit) = from.next_if(char::is_ascii_digit) {
        out.push(digit);
    }
    out.trim_start_matches('0').into()
}

/// Orders names without regard to case, and numbers inside them by value.
fn natural(a: &str, b: &str) -> Ordering {
    let (mut x, mut y) = (a.chars().flat_map(char::to_lowercase).peekable(), b.chars().flat_map(char::to_lowercase).peekable());
    loop {
        let order = match (x.peek(), y.peek()) {
            (None, None) => return a.cmp(b),
            (Some(c), Some(d)) if c.is_ascii_digit() && d.is_ascii_digit() => {
                let (m, n) = (digits(&mut x), digits(&mut y));
                m.len().cmp(&n.len()).then(m.cmp(&n))
            }
            (c, d) => {
                let order = c.cmp(&d);
                x.next();
                y.next();
                order
            }
        };
        if order != Ordering::Equal {
            return order;
        }
    }
}

pub fn parent(id: &str) -> &str {
    id.rsplit_once('/').map_or("", |(parent, _)| parent)
}
pub fn leaf(id: &str) -> &str {
    id.rsplit_once('/').map_or(id, |(_, leaf)| leaf)
}
pub fn join(folder: &str, name: &str) -> String {
    if folder.is_empty() { name.into() } else { format!("{folder}/{name}") }
}

pub enum Saved {
    /// The text now on disk, to pass to the next save.
    Written(String),
    /// The file no longer matches what was last read, so nothing was written.
    Conflict { disk: Box<RequestDefinition>, version: String },
}

/// Reads and writes one collection as YAML files.
/// An id is a path below the requests folder, always with forward slashes.
pub struct Store {
    pub root: PathBuf,
    trash: Trash,
    cache: HashMap<String, (Option<SystemTime>, u64, RequestRow)>,
}

impl Store {
    pub fn open(root: &Path, trash: Trash) -> Res<Self> {
        let marker = root.join("tricurlatops.yaml");
        if marker.exists() && read::<Marker>(&marker)?.version > FORMAT_VERSION {
            return Err("This workspace was saved by a newer version of TriCurlAtops.".into());
        }
        for folder in ["requests", "environments"] {
            let folder = root.join(folder);
            fs::create_dir_all(&folder).map_err(at(&folder))?;
        }
        if !marker.exists() {
            write_file(&marker, &format!("version: {FORMAT_VERSION}\n"))?;
        }
        Ok(Self { root: root.into(), trash, cache: HashMap::new() })
    }

    fn locate(&self, id: &str) -> Res<PathBuf> {
        let bad = |part: &str| matches!(part, "" | "." | "..") || part.contains(['\\', ':']);
        if !id.is_empty() && id.split('/').any(bad) {
            return Err(format!("\"{id}\" is not inside this collection."));
        }
        let mut path = self.root.join("requests");
        path.extend(id.split('/').filter(|part| !part.is_empty()));
        Ok(path)
    }

    fn free_id(&self, folder: &str, base: &str, current: Option<&str>) -> Res<String> {
        for n in 1.. {
            let name = if n == 1 { format!("{base}.yaml") } else { format!("{base}-{n}.yaml") };
            let id = join(folder, &name);
            if Some(id.as_str()) == current || !self.locate(&id)?.exists() {
                return Ok(id);
            }
        }
        unreachable!("the numbers do not run out")
    }

    pub fn tree(&mut self) -> Res<Tree> {
        let mut tree = Tree::default();
        self.visit("", &mut tree)?;
        Ok(tree)
    }

    fn visit(&mut self, folder: &str, tree: &mut Tree) -> Res<()> {
        let path = self.locate(folder)?;
        let mut entries: Vec<(String, fs::DirEntry)> = fs::read_dir(&path)
            .map_err(at(&path))?
            .filter_map(Result::ok)
            .filter_map(|entry| Some((entry.file_name().into_string().ok()?, entry)))
            .collect();
        entries.sort_by(|a, b| natural(&a.0, &b.0));
        for (name, entry) in entries {
            let id = join(folder, &name);
            let Ok(details) = entry.metadata() else { continue };
            if details.is_dir() {
                if !name.starts_with('.') {
                    tree.folders.push(id.clone());
                    self.visit(&id, tree)?;
                }
            } else if name.ends_with(".yaml") && name != FOLDER_FILE {
                let stamp = (details.modified().ok(), details.len());
                if let Some((time, size, row)) = self.cache.get(&id)
                    && (*time, *size) == stamp
                {
                    tree.requests.push(row.clone());
                    continue;
                }
                match self.read(&id) {
                    Ok((RequestDefinition { name, method, url, .. }, _)) => {
                        let row = RequestRow { id: id.clone(), folder: folder.into(), name, method, url };
                        self.cache.insert(id, (stamp.0, stamp.1, row.clone()));
                        tree.requests.push(row);
                    }
                    Err(message) => tree.problems.push((id, message)),
                }
            }
        }
        Ok(())
    }

    /// Reads a request, along with the text of its file. A save needs that text to notice other people's edits.
    pub fn read(&self, id: &str) -> Res<(RequestDefinition, String)> {
        let file = self.locate(id)?;
        let text = fs::read_to_string(&file).map_err(at(&file))?;
        Ok((parse(&text)?, text))
    }

    /// Writes a request, unless its file no longer matches `version`. Without a version it always writes.
    pub fn save(&self, id: &str, definition: &RequestDefinition, version: Option<&str>) -> Res<Saved> {
        let file = self.locate(id)?;
        let text = to_yaml(definition)?;
        if !file.exists() {
            // Someone deleted the file while it was open. Writing it again keeps the user's work.
            let folder = self.locate(parent(id))?;
            fs::create_dir_all(&folder).map_err(at(&folder))?;
        } else if let Some(version) = version {
            let disk = fs::read_to_string(&file).map_err(at(&file))?;
            if disk != text && disk != version {
                return Ok(Saved::Conflict { disk: Box::new(parse(&disk)?), version: disk });
            }
            if disk == text {
                return Ok(Saved::Written(text));
            }
        }
        write_file(&file, &text)?;
        Ok(Saved::Written(text))
    }

    pub fn create(&self, folder: &str, definition: &RequestDefinition) -> Res<String> {
        let path = self.locate(folder)?;
        fs::create_dir_all(&path).map_err(at(&path))?;
        let name = if definition.name.is_empty() { "request" } else { &definition.name };
        let id = self.free_id(folder, &slug(name), None)?;
        write_file(&self.locate(&id)?, &to_yaml(definition)?)?;
        Ok(id)
    }

    pub fn relocate(&self, id: &str, folder: &str, name: &str) -> Res<String> {
        let (mut definition, version) = self.read(id)?;
        let renamed = definition.name != name;
        if renamed {
            definition.name = name.into();
            self.save(id, &definition, Some(&version))?;
        }
        // An unnamed request keeps its file name, because there is no name to take one from.
        let base = if renamed && !name.is_empty() { slug(name) } else { leaf(id).trim_end_matches(".yaml").into() };
        let next = self.free_id(folder, &base, (parent(id) == folder).then_some(id))?;
        if next != id {
            let path = self.locate(folder)?;
            fs::create_dir_all(&path).map_err(at(&path))?;
            let from = self.locate(id)?;
            fs::rename(&from, self.locate(&next)?).map_err(at(&from))?;
        }
        Ok(next)
    }

    pub fn remove(&self, id: &str) -> Res<()> {
        if id.is_empty() {
            return Err("The whole collection cannot be removed.".into());
        }
        (self.trash)(&self.locate(id)?)
    }

    pub fn create_folder(&self, parent: &str, name: &str) -> Res<String> {
        let id = join(parent, &folder_name(name)?);
        let path = self.locate(&id)?;
        if path.exists() {
            return Err(format!("A folder called \"{}\" is already there.", leaf(&id)));
        }
        fs::create_dir_all(&path).map_err(at(&path))?;
        Ok(id)
    }

    pub fn rename_folder(&self, id: &str, name: &str) -> Res<String> {
        let next = join(parent(id), &folder_name(name)?);
        if next == id {
            return Ok(next);
        }
        let (from, to) = (self.locate(id)?, self.locate(&next)?);
        // Changing only the case finds the folder itself on Windows and macOS.
        if next.to_lowercase() != id.to_lowercase() && to.exists() {
            return Err(format!("A folder called \"{}\" is already there.", leaf(&next)));
        }
        fs::rename(&from, &to).map_err(at(&from))?;
        Ok(next)
    }

    pub fn read_folder(&self, id: &str) -> Res<FolderSettings> {
        let file = self.locate(id)?.join(FOLDER_FILE);
        if file.exists() { read(&file) } else { Ok(FolderSettings::default()) }
    }

    pub fn write_folder(&self, id: &str, folder: &FolderSettings) -> Res<()> {
        let file = self.locate(id)?.join(FOLDER_FILE);
        if *folder != FolderSettings::default() {
            write_file(&file, &to_yaml(folder)?)
        } else if file.exists() {
            fs::remove_file(&file).map_err(at(&file))
        } else {
            Ok(())
        }
    }

    /// Gets the headers and auth that a request takes from the folders around it. Inner folders win.
    pub fn inherited(&self, request_id: Option<&str>) -> Res<(Vec<Pair>, Auth)> {
        let mut headers: Vec<Pair> = vec![];
        let mut auth = Auth::None;
        let mut folders = vec![""];
        if let Some(id) = request_id {
            folders.extend(id.match_indices('/').map(|(at, _)| &id[..at]));
        }
        for folder in folders {
            if !self.locate(folder)?.exists() {
                break;
            }
            let settings = self.read_folder(folder)?;
            for header in settings.headers.into_iter().filter(Pair::is_on) {
                match headers.iter_mut().find(|h| h.name.eq_ignore_ascii_case(&header.name)) {
                    Some(outer) => *outer = header,
                    None => headers.push(header),
                }
            }
            if settings.auth != Auth::Inherit {
                auth = settings.auth;
            }
        }
        Ok((headers, auth))
    }

    pub fn environments(&self) -> Res<Environments> {
        let shared = read::<Marker>(&self.root.join("tricurlatops.yaml"))?.variables;
        let folder = self.root.join("environments");
        let mut ids: Vec<String> = fs::read_dir(&folder)
            .map_err(at(&folder))?
            .filter_map(|entry| entry.ok()?.file_name().into_string().ok()?.strip_suffix(".yaml").map(str::to_owned))
            .collect();
        ids.sort();
        let list = ids.into_iter().map(|id| {
            let file = folder.join(format!("{id}.yaml"));
            let mut environment: Environment = read(&file).map_err(|e| format!("{}: {e}", file.display()))?;
            if environment.name.is_empty() {
                environment.name = id.clone();
            }
            environment.id = id;
            Ok(environment)
        });
        Ok(Environments { shared, list: list.collect::<Res<_>>()? })
    }

    /// Writes every environment, and moves the files of removed ones to the Recycle Bin.
    /// The result carries the ids that new environments were given.
    pub fn save_environments(&self, value: &Environments) -> Res<Environments> {
        // Reading first makes sure that a damaged file is never mistaken for a removed one.
        let before: Vec<String> = self.environments()?.list.into_iter().map(|e| e.id).collect();
        let file = self.root.join("tricurlatops.yaml");
        let marker = Marker { variables: value.shared.clone(), ..read(&file)? };
        write_file(&file, &to_yaml(&marker)?)?;

        let folder = self.root.join("environments");
        let mut kept: HashSet<String> = HashSet::new();
        for environment in &value.list {
            let mut id = environment.id.clone();
            if !before.contains(&id) {
                let base = slug(&environment.name);
                id = base.clone();
                let mut n = 2;
                while before.contains(&id) || kept.contains(&id) {
                    id = format!("{base}-{n}");
                    n += 1;
                }
            }
            let file = folder.join(format!("{id}.yaml"));
            let text = to_yaml(environment)?;
            if fs::read_to_string(&file).ok().as_ref() != Some(&text) {
                write_file(&file, &text)?;
            }
            kept.insert(id);
        }
        for id in before.iter().filter(|id| !kept.contains(*id)) {
            (self.trash)(&folder.join(format!("{id}.yaml")))?;
        }
        self.environments()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_files_that_windows_accepts() {
        assert_eq!([slug("CON"), slug("Zoë / 1"), slug("日本")], ["con-request", "zoe-1", "request"]);
        assert_eq!(folder_name(" .a:/b? ").unwrap(), "a b");
        assert!(folder_name("..").is_err());
    }
    #[test]
    fn sorts_numbers_by_value() {
        let mut names = ["r10", "R2", "r1", "a"];
        names.sort_by(|a, b| natural(a, b));
        assert_eq!(names, ["a", "r1", "R2", "r10"]);
    }
}
