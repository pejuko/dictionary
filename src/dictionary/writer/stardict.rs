use std::collections::HashSet;
use std::cmp::Ordering;
use std::fs;
use std::io::{Write, BufWriter};

use crate::dictionary::{Dictionary, Meaning, Term, WordClass};
use crate::error::Result;

use super::escape_xml;

/// Compare two UTF-8 strings using the StarDict comparison algorithm:
/// case-insensitive ASCII comparison with case-sensitive tiebreaker.
fn stardict_compare(a: &[u8], b: &[u8]) -> Ordering {
    let a_str = std::str::from_utf8(a).unwrap_or("");
    let b_str = std::str::from_utf8(b).unwrap_or("");

    // Case-insensitive ASCII comparison
    let ci_cmp = a_str
        .bytes()
        .map(|b| b.to_ascii_lowercase())
        .cmp(b_str.bytes().map(|b| b.to_ascii_lowercase()));

    if ci_cmp != Ordering::Equal {
        return ci_cmp;
    }

    // Case-sensitive tiebreaker
    a_str.cmp(b_str)
}

/// Format a Term as Pango markup for StarDict.
fn format_term_as_pango(term: &Term) -> String {
    let mut out = String::new();

    // Headword in bold
    out.push_str(&format!("<b>{}</b>", escape_xml(&term.headword)));

    // Pronunciations in italic
    if !term.pronunciations.is_empty() {
        let mut pron_keys: Vec<&String> = term.pronunciations.keys().collect();
        pron_keys.sort();
        for name in pron_keys {
            if term.pronunciations.len() > 1 && *name == "wiki" {
                continue;
            }
            let pronunciations = &term.pronunciations[name];
            if !name.is_empty() && *name != "wiki" {
                out.push_str(&format!(" <i>{}</i>: ", name));
            }
            out.push_str(&escape_xml(&pronunciations.join(", ")));
        }
    }

    out.push_str("<br>");

    // Word classes and meanings
    let mut classes: Vec<&WordClass> = term.classes.keys().collect();
    classes.sort_by_key(|c| c.as_str());
    for word_class in classes {
        let meanings = &term.classes[word_class];
        if meanings.is_empty() {
            continue;
        }

        out.push_str(&format!("<b>{}</b>", escape_xml(word_class.as_str())));

        // Collect all translations across meanings
        let mut translations = HashSet::new();
        for meaning in meanings.values() {
            for translation in &meaning.translations {
                translations.insert(translation);
            }
        }

        // Write translations
        if !translations.is_empty() {
            out.push_str("<ul>");
            let transl_vec: Vec<&str> = translations.iter().map(|string| string.as_str()).collect();
            out.push_str(&format!("<li>{}</li>", escape_xml(transl_vec.join(" | ").as_str())));
            out.push_str("</ul>");
        }

        // Write meanings as ordered list
        out.push_str("<ol>");
        let mut values: Vec<&Meaning> = meanings.values().collect();
        values.sort_by(|a, b| a.order.cmp(&b.order));
        for meaning in values {
            if meaning.description.is_empty() {
                continue;
            }
            out.push_str(&format!("<li>{}</li>", escape_xml(&meaning.description)));
        }
        out.push_str("</ol>");
    }

    out
}

struct IndexEntry {
    word: String,
    offset: u32,
    size: u32,
}

/// Write a StarDict dictionary package to the specified output directory.
pub fn to_stardict(dict: &Dictionary, output_path: &str, force: bool) -> Result<()> {
    // Check output directory
    let output = fs::metadata(output_path);
    match output {
        Ok(metadata) => {
            if metadata.is_file() {
                return Err(crate::error::Error::OutputIsFile {
                    path: output_path.to_string(),
                });
            } else if metadata.is_dir() && !force {
                return Err(crate::error::Error::OutputExists {
                    path: output_path.to_string(),
                });
            }
        }
        Err(_) => {
            fs::create_dir_all(output_path)?;
        }
    }

    // Build sorted index of all words (headwords + inflections)
    // First, collect all unique terms and their Pango data
    let mut term_data: Vec<(String, String)> = Vec::new(); // (headword_key, pango_markup)

    for (key, term) in &dict.terms {
        if term.is_empty() {
            continue;
        }
        let pango = format_term_as_pango(term);
        term_data.push((key.clone(), pango));
    }

    // Sort term_data by headword using stardict_compare
    term_data.sort_by(|a, b| stardict_compare(a.0.as_bytes(), b.0.as_bytes()));

    // Build a map from headword key to (offset, size) for inflection lookups
    let mut headword_offsets: std::collections::HashMap<String, (u32, u32)> =
        std::collections::HashMap::new();

    // Write .dict file and record offsets
    let dict_path = format!("{}/{}-{}", output_path, dict.source_language, dict.target_language);
    let dict_file_path = format!("{}.dict", dict_path);

    let dict_file = fs::File::create(&dict_file_path)?;
    let mut dict_writer = BufWriter::new(dict_file);

    let mut current_offset: u32 = 0;
    for (key, pango) in &term_data {
        let pango_bytes = pango.as_bytes();
        let size = pango_bytes.len() as u32;
        headword_offsets.insert(key.clone(), (current_offset, size));
        dict_writer.write_all(pango_bytes)?;
        current_offset += size;
    }
    drop(dict_writer);

    // Build index entries: headwords + inflections
    let mut index_entries: Vec<IndexEntry> = Vec::new();

    for (key, term) in &dict.terms {
        if term.is_empty() {
            continue;
        }
        let (offset, size) = headword_offsets
            .get(key)
            .expect("headword offset should exist for non-empty term");

        // Add headword entry
        index_entries.push(IndexEntry {
            word: key.clone(),
            offset: *offset,
            size: *size,
        });

        // Add inflection entries
        for inflection in &term.inflections {
            let inflection_lower = inflection.to_lowercase();
            if inflection_lower != *key {
                index_entries.push(IndexEntry {
                    word: inflection_lower,
                    offset: *offset,
                    size: *size,
                });
            }
        }
    }

    // Sort all index entries using stardict_compare
    index_entries.sort_by(|a, b| stardict_compare(a.word.as_bytes(), b.word.as_bytes()));

    // Write .idx file
    let idx_file_path = format!("{}.idx", dict_path);
    let idx_file = fs::File::create(&idx_file_path)?;
    let mut idx_writer = BufWriter::new(idx_file);

    for entry in &index_entries {
        // Write word_str (UTF-8, null-terminated)
        idx_writer.write_all(entry.word.as_bytes())?;
        idx_writer.write_all(&[0u8])?;

        // Write word_data_offset (32-bit big-endian)
        idx_writer.write_all(&entry.offset.to_be_bytes())?;

        // Write word_data_size (32-bit big-endian)
        idx_writer.write_all(&entry.size.to_be_bytes())?;
    }
    drop(idx_writer);

    let idx_file_size = fs::metadata(&idx_file_path)?.len() as u32;

    // Write .ifo file
    let ifo_file_path = format!("{}.ifo", dict_path);
    let ifo_content = format!(
        "StarDict's dict ifo file\n\
         version=3.0.0\n\
         bookname={}\n\
         wordcount={}\n\
         idxfilesize={}\n\
         sametypesequence=h\n\
         author={}\n\
         description={}\n",
        dict.title,
        index_entries.len(),
        idx_file_size,
        dict.author,
        format!("{}-{} dictionary", dict.source_language, dict.target_language)
    );
    fs::write(&ifo_file_path, ifo_content)?;

    Ok(())
}
