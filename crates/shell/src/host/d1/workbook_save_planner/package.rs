//! Ordered, lazy workbook package overlay used by the mutation planner.
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

pub(in crate::host::d1) trait EntrySource {
    fn paths(&mut self) -> Result<Vec<String>, String>;
    fn read_text(&mut self, path: &str) -> Result<Arc<String>, String>;
    fn can_patch(&mut self, path: &str) -> Result<bool, String>;
    fn contains_text(&mut self, path: &str, needle: &str) -> Result<bool, String>;
    fn short_date_pattern(&mut self) -> Result<String, String>;
    fn release_text(&mut self, path: &str);
    fn has(&mut self, path: &str) -> Result<bool, String> {
        Ok(self.paths()?.iter().any(|entry| entry == path))
    }
}

#[derive(Debug, Default, PartialEq, Eq)]
pub(in crate::host::d1) struct MutationPlan {
    pub replaced: Vec<(String, String)>,
    pub added: Vec<(String, String)>,
    pub added_binary: Vec<(String, Vec<u8>)>,
    pub removed_entries: Vec<String>,
    pub added_entries: Vec<String>,
    pub touched_entries: Vec<String>,
}

struct OrderedMap<T> {
    index: HashMap<String, usize>,
    entries: Vec<Option<(String, T)>>,
}
impl<T> Default for OrderedMap<T> {
    fn default() -> Self {
        Self {
            index: HashMap::new(),
            entries: Vec::new(),
        }
    }
}
impl<T> OrderedMap<T> {
    fn contains(&self, key: &str) -> bool {
        self.index.contains_key(key)
    }
    fn get(&self, key: &str) -> Option<&T> {
        self.index
            .get(key)
            .and_then(|index| self.entries[*index].as_ref())
            .map(|(_, value)| value)
    }
    fn insert(&mut self, key: String, value: T) {
        if let Some(&index) = self.index.get(&key) {
            self.entries[index] = Some((key, value));
        } else {
            self.index.insert(key.clone(), self.entries.len());
            self.entries.push(Some((key, value)));
        }
    }
    fn remove(&mut self, key: &str) -> bool {
        if let Some(index) = self.index.remove(key) {
            self.entries[index] = None;
            true
        } else {
            false
        }
    }
    fn keys(&self) -> impl Iterator<Item = &str> {
        self.entries.iter().flatten().map(|(key, _)| key.as_str())
    }
    fn into_entries(self) -> impl Iterator<Item = (String, T)> {
        self.entries.into_iter().flatten()
    }
}

pub(super) struct PackageEditor<'a> {
    source: &'a mut dyn EntrySource,
    overlay: OrderedMap<Arc<String>>,
    binary: OrderedMap<Vec<u8>>,
    removed: OrderedMap<()>,
    added: OrderedMap<()>,
}
impl<'a> PackageEditor<'a> {
    pub fn new(source: &'a mut dyn EntrySource) -> Self {
        Self {
            source,
            overlay: OrderedMap::default(),
            binary: OrderedMap::default(),
            removed: OrderedMap::default(),
            added: OrderedMap::default(),
        }
    }
    pub fn paths(&mut self) -> Result<Vec<String>, String> {
        let mut paths = self.source.paths()?;
        paths.retain(|path| !self.removed.contains(path));
        paths.extend(self.added.keys().map(str::to_owned));
        paths.extend(self.binary.keys().map(str::to_owned));
        Ok(paths)
    }
    pub fn has(&mut self, path: &str) -> Result<bool, String> {
        if self.removed.contains(path) {
            return Ok(false);
        }
        if self.overlay.contains(path) || self.binary.contains(path) {
            return Ok(true);
        }
        self.source.has(path)
    }
    pub fn read_text(&mut self, path: &str) -> Result<Arc<String>, String> {
        if !self.removed.contains(path) {
            if let Some(text) = self.overlay.get(path) {
                return Ok(text.clone());
            }
            if self.source.has(path)? {
                return self.source.read_text(path);
            }
        }
        Err(format!("Workbook is missing {path}."))
    }
    pub fn write(&mut self, path: &str, content: String) -> Result<(), String> {
        self.write_shared(path, Arc::new(content))
    }
    pub fn add(&mut self, path: &str, content: String) {
        self.add_shared(path, Arc::new(content));
    }
    pub fn write_shared(&mut self, path: &str, content: Arc<String>) -> Result<(), String> {
        if self.removed.contains(path) {
            return Err(format!("Cannot write removed entry {path}."));
        }
        self.overlay.insert(path.to_owned(), content);
        Ok(())
    }
    pub fn add_shared(&mut self, path: &str, content: Arc<String>) {
        self.added.insert(path.to_owned(), ());
        self.overlay.insert(path.to_owned(), content);
    }
    pub fn add_binary(&mut self, path: &str, bytes: Vec<u8>) -> Result<(), String> {
        if self.removed.contains(path) {
            return Err(format!("Cannot write removed entry {path}."));
        }
        self.binary.insert(path.to_owned(), bytes);
        Ok(())
    }
    pub fn remove(&mut self, path: &str) {
        self.overlay.remove(path);
        if !self.added.remove(path) {
            self.removed.insert(path.to_owned(), ());
        }
    }
    pub fn removed_paths(&self) -> Vec<String> {
        self.removed.keys().map(str::to_owned).collect()
    }
    pub fn can_patch(&mut self, path: &str) -> Result<bool, String> {
        if self.overlay.contains(path) {
            Ok(true)
        } else {
            self.source.can_patch(path)
        }
    }
    pub fn contains_text(&mut self, path: &str, needle: &str) -> Result<bool, String> {
        if let Some(text) = self.overlay.get(path) {
            Ok(text.contains(needle))
        } else {
            self.source.contains_text(path, needle)
        }
    }
    pub fn release_source_text(&mut self, path: &str) {
        self.source.release_text(path);
    }
    pub fn short_date_pattern(&mut self) -> Result<String, String> {
        self.source.short_date_pattern()
    }
    pub fn read_optional(&mut self, path: &str) -> Result<Option<Arc<String>>, String> {
        if self.has(path)? {
            Ok(Some(self.read_text(path)?))
        } else {
            Ok(None)
        }
    }
    pub fn write_touched(
        &mut self,
        path: &str,
        content: String,
        touched: &mut HashSet<String>,
    ) -> Result<(), String> {
        self.write(path, content)?;
        touched.insert(path.to_owned());
        Ok(())
    }
    pub fn add_touched(&mut self, path: &str, content: String, touched: &mut HashSet<String>) {
        self.add(path, content);
        touched.insert(path.to_owned());
    }
    pub fn upsert_touched(
        &mut self,
        path: &str,
        content: String,
        exists: bool,
        touched: &mut HashSet<String>,
    ) -> Result<(), String> {
        if exists {
            self.write_touched(path, content, touched)
        } else {
            self.add_touched(path, content, touched);
            Ok(())
        }
    }
    pub fn write_if_changed(
        &mut self,
        path: &str,
        original: &str,
        updated: String,
        touched: &mut HashSet<String>,
    ) -> Result<(), String> {
        if updated != original {
            self.write_touched(path, updated, touched)?;
        }
        Ok(())
    }
    pub fn remove_touched(&mut self, path: &str, touched: &mut HashSet<String>) {
        self.remove(path);
        touched.insert(path.to_owned());
    }
    pub fn remove_part_with_override(
        &mut self,
        path: &str,
        touch_removed: bool,
        touched: &mut HashSet<String>,
    ) -> Result<(), String> {
        if !self.has(path)? {
            return Ok(());
        }
        let rels = super::xml::rels_path(path);
        let has_rels = self.has(&rels)?;
        for target in [Some(path), has_rels.then_some(rels.as_str())]
            .into_iter()
            .flatten()
        {
            if touch_removed {
                self.remove_touched(target, touched);
            } else {
                self.remove(target);
            }
        }
        self.remove_override(path, touched)
    }
    pub fn xml_parts_in(&mut self, dir: &str) -> Result<Vec<String>, String> {
        Ok(self
            .paths()?
            .into_iter()
            .filter(|path| {
                path.strip_prefix(dir)
                    .is_some_and(|rest| !rest.contains('/') && rest.ends_with(".xml"))
            })
            .collect())
    }
    pub fn ensure_override(
        &mut self,
        part_path: &str,
        content_type: &str,
        touched: &mut HashSet<String>,
    ) -> Result<(), String> {
        const PATH: &str = "[Content_Types].xml";
        let xml = self.read_text(PATH)?;
        let part_name = format!("/{part_path}");
        if xml.contains(&format!("PartName=\"{part_name}\"")) {
            return Ok(());
        }
        let at = xml
            .rfind("</Types>")
            .ok_or("[Content_Types].xml is malformed.")?;
        let el = format!(
            "<Override PartName=\"{}\" ContentType=\"{}\"/>",
            super::xml::escape(&part_name),
            super::xml::escape(content_type)
        );
        self.write_touched(PATH, super::xml::insert_at(&xml, at, &el), touched)
    }
    pub fn remove_override(
        &mut self,
        part_path: &str,
        touched: &mut HashSet<String>,
    ) -> Result<(), String> {
        const PATH: &str = "[Content_Types].xml";
        let Some(types) = self.read_optional(PATH)? else {
            return Ok(());
        };
        let target = format!("/{part_path}");
        let matching: Vec<_> = super::xml::root_elements(&types, "Override")?
            .into_iter()
            .filter(|e| e.attribute("PartName") == Some(target.as_str()))
            .collect();
        if !matching.is_empty() {
            self.write_touched(
                PATH,
                super::xml::remove_elements(&types, &matching),
                touched,
            )?;
        }
        Ok(())
    }
    pub fn ensure_default_type(
        &mut self,
        ext: &str,
        mime: &str,
        touched: &mut HashSet<String>,
    ) -> Result<(), String> {
        const PATH: &str = "[Content_Types].xml";
        let xml = self.read_text(PATH)?;
        for found in super::xml::regex_flags(r#"<Default\b[^>]*\bExtension="([^"]+)"[^>]*/>"#, "g")?
            .try_find_iter(&xml)
        {
            if found
                .map_err(|e| e.to_string())?
                .get(1)
                .is_some_and(|v| v.eq_ignore_ascii_case(ext))
            {
                return Ok(());
            }
        }
        let at = xml
            .rfind("</Types>")
            .ok_or("[Content_Types].xml is malformed.")?;
        let el = format!(
            "<Default Extension=\"{}\" ContentType=\"{}\"/>",
            super::xml::escape(ext),
            super::xml::escape(mime)
        );
        self.write_touched(PATH, super::xml::insert_at(&xml, at, &el), touched)
    }
    pub fn register_workbook_part(
        &mut self,
        path: &str,
        content: String,
        rel_type: &str,
        target: &str,
        content_type: &str,
        touched: &mut HashSet<String>,
    ) -> Result<(), String> {
        self.add_touched(path, content, touched);
        const RELS: &str = "xl/_rels/workbook.xml.rels";
        let rels = self.read_text(RELS)?;
        if !rels.contains(&format!("Type=\"{rel_type}\"")) {
            let id = super::sheets::next_free_relationship_id(&rels);
            let entry =
                format!("<Relationship Id=\"{id}\" Type=\"{rel_type}\" Target=\"{target}\"/>");
            self.write_touched(
                RELS,
                rels.replace("</Relationships>", &format!("{entry}</Relationships>")),
                touched,
            )?;
        }
        self.ensure_override(path, content_type, touched)
    }
    pub fn allocate_free_path(
        &mut self,
        prefix: &str,
        suffix: &str,
        err: &str,
    ) -> Result<String, String> {
        for i in 1..10_000 {
            let p = format!("{prefix}{i}{suffix}");
            if !self.has(&p)? {
                return Ok(p);
            }
        }
        Err(err.to_owned())
    }
    pub fn into_plan(self, touched: HashSet<String>) -> MutationPlan {
        let mut plan = MutationPlan::default();
        for (path, text) in self.overlay.into_entries() {
            let text = Arc::try_unwrap(text).unwrap_or_else(|shared| (*shared).clone());
            if self.added.contains(&path) {
                plan.added.push((path, text));
            } else {
                plan.replaced.push((path, text));
            }
        }
        plan.added_entries
            .extend(self.added.keys().map(str::to_owned));
        plan.added_entries
            .extend(self.binary.keys().map(str::to_owned));
        plan.added_binary.extend(self.binary.into_entries());
        plan.removed_entries
            .extend(self.removed.keys().map(str::to_owned));
        plan.touched_entries.extend(touched);
        let js_order =
            |left: &String, right: &String| left.encode_utf16().cmp(right.encode_utf16());
        plan.added_entries.sort_by(js_order);
        plan.removed_entries.sort_by(js_order);
        plan.touched_entries.sort_by(js_order);
        plan
    }
}

#[cfg(test)]
pub(super) struct MemSource {
    pub entries: Vec<(String, String)>,
    pub too_large: Vec<String>,
    pub short_date: String,
    pub patchable: bool,
}
#[cfg(test)]
impl MemSource {
    pub fn new<I, K, V>(entries: I) -> Self
    where
        I: IntoIterator<Item = (K, V)>,
        K: Into<String>,
        V: Into<String>,
    {
        Self {
            entries: entries
                .into_iter()
                .map(|(k, v)| (k.into(), v.into()))
                .collect(),
            too_large: Vec::new(),
            short_date: "m/d/yyyy".into(),
            patchable: true,
        }
    }
}
#[cfg(test)]
impl EntrySource for MemSource {
    fn paths(&mut self) -> Result<Vec<String>, String> {
        Ok(self.entries.iter().map(|(path, _)| path.clone()).collect())
    }
    fn read_text(&mut self, path: &str) -> Result<Arc<String>, String> {
        self.entries
            .iter()
            .find(|(name, _)| name == path)
            .map(|(_, xml)| Arc::new(xml.clone()))
            .ok_or_else(|| format!("Workbook is missing {path}."))
    }
    fn can_patch(&mut self, path: &str) -> Result<bool, String> {
        Ok(self.patchable && !self.too_large.iter().any(|large| large == path))
    }
    fn contains_text(&mut self, path: &str, needle: &str) -> Result<bool, String> {
        Ok(self
            .entries
            .iter()
            .find(|(name, _)| name == path)
            .is_some_and(|(_, xml)| xml.contains(needle)))
    }
    fn release_text(&mut self, _: &str) {}
    fn short_date_pattern(&mut self) -> Result<String, String> {
        Ok(self.short_date.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn overlay_reads_earlier_writes_and_preserves_plan_order() {
        let mut source = MemSource::new([("a", "source:a"), ("b", "source:b")]);
        source.patchable = false;
        let mut editor = PackageEditor::new(&mut source);
        editor.write("b", "changed".into()).unwrap();
        editor.add("new", "first".into());
        editor.add("other", "second".into());
        editor.add("new", "last".into());
        editor.remove("a");
        assert_eq!(editor.read_text("b").unwrap().as_str(), "changed");
        assert!(editor.read_text("a").is_err());
        assert_eq!(editor.paths().unwrap(), vec!["b", "new", "other"]);
        let plan = editor.into_plan(HashSet::from(["b".into(), "a".into()]));
        assert_eq!(plan.replaced, vec![("b".into(), "changed".into())]);
        assert_eq!(
            plan.added,
            vec![
                ("new".into(), "last".into()),
                ("other".into(), "second".into())
            ]
        );
        assert_eq!(plan.removed_entries, vec!["a"]);
        assert_eq!(plan.touched_entries, vec!["a", "b"]);
    }
}
