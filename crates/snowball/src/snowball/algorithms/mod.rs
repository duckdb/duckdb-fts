//! Generated from libstemmer/modules.txt by scripts/update_snowball.sh

use crate::snowball::SnowballEnv;

pub mod arabic_stemmer;
pub mod armenian_stemmer;
pub mod basque_stemmer;
pub mod catalan_stemmer;
pub mod czech_stemmer;
pub mod danish_stemmer;
pub mod dutch_porter_stemmer;
pub mod dutch_stemmer;
pub mod english_stemmer;
pub mod esperanto_stemmer;
pub mod estonian_stemmer;
pub mod finnish_stemmer;
pub mod french_stemmer;
pub mod german_stemmer;
pub mod greek_stemmer;
pub mod hindi_stemmer;
pub mod hungarian_stemmer;
pub mod indonesian_stemmer;
pub mod irish_stemmer;
pub mod italian_stemmer;
pub mod lithuanian_stemmer;
pub mod lovins_stemmer;
pub mod nepali_stemmer;
pub mod norwegian_stemmer;
pub mod persian_stemmer;
pub mod polish_stemmer;
pub mod porter_stemmer;
pub mod portuguese_stemmer;
pub mod romanian_stemmer;
pub mod russian_stemmer;
pub mod serbian_stemmer;
pub mod sesotho_stemmer;
pub mod spanish_stemmer;
pub mod swedish_stemmer;
pub mod tamil_stemmer;
pub mod turkish_stemmer;
pub mod yiddish_stemmer;

pub static NAMES: &[&str] = &[
    "arabic",
    "armenian",
    "basque",
    "catalan",
    "czech",
    "danish",
    "dutch",
    "dutch_porter",
    "english",
    "esperanto",
    "estonian",
    "finnish",
    "french",
    "german",
    "greek",
    "hindi",
    "hungarian",
    "indonesian",
    "irish",
    "italian",
    "lithuanian",
    "nepali",
    "norwegian",
    "persian",
    "polish",
    "porter",
    "portuguese",
    "romanian",
    "russian",
    "serbian",
    "sesotho",
    "spanish",
    "swedish",
    "tamil",
    "turkish",
    "yiddish",
];

pub fn find(name: &str) -> Option<fn(&mut SnowballEnv) -> bool> {
    let stem: fn(&mut SnowballEnv) -> bool = match name {
        "arabic" | "ar" | "ara" => arabic_stemmer::stem,
        "armenian" | "hy" | "hye" | "arm" => armenian_stemmer::stem,
        "basque" | "eu" | "eus" | "baq" => basque_stemmer::stem,
        "catalan" | "ca" | "cat" => catalan_stemmer::stem,
        "czech" | "cs" | "ces" | "cze" => czech_stemmer::stem,
        "danish" | "da" | "dan" => danish_stemmer::stem,
        "dutch" | "nl" | "dut" | "nld" | "kraaij_pohlmann" => dutch_stemmer::stem,
        "dutch_porter" => dutch_porter_stemmer::stem,
        "english" | "en" | "eng" => english_stemmer::stem,
        "esperanto" | "eo" | "epo" => esperanto_stemmer::stem,
        "estonian" | "et" | "est" => estonian_stemmer::stem,
        "finnish" | "fi" | "fin" => finnish_stemmer::stem,
        "french" | "fr" | "fre" | "fra" => french_stemmer::stem,
        "german" | "de" | "ger" | "deu" => german_stemmer::stem,
        "greek" | "el" | "gre" | "ell" => greek_stemmer::stem,
        "hindi" | "hi" | "hin" => hindi_stemmer::stem,
        "hungarian" | "hu" | "hun" => hungarian_stemmer::stem,
        "indonesian" | "id" | "ind" => indonesian_stemmer::stem,
        "irish" | "ga" | "gle" => irish_stemmer::stem,
        "italian" | "it" | "ita" => italian_stemmer::stem,
        "lithuanian" | "lt" | "lit" => lithuanian_stemmer::stem,
        "nepali" | "ne" | "nep" => nepali_stemmer::stem,
        "norwegian" | "no" | "nor" => norwegian_stemmer::stem,
        "persian" | "fa" | "fas" | "pers" => persian_stemmer::stem,
        "polish" | "pl" | "pol" => polish_stemmer::stem,
        "porter" => porter_stemmer::stem,
        "portuguese" | "pt" | "por" => portuguese_stemmer::stem,
        "romanian" | "ro" | "rum" | "ron" => romanian_stemmer::stem,
        "russian" | "ru" | "rus" => russian_stemmer::stem,
        "serbian" | "sr" | "srp" => serbian_stemmer::stem,
        "sesotho" | "st" | "sot" => sesotho_stemmer::stem,
        "spanish" | "es" | "esl" | "spa" => spanish_stemmer::stem,
        "swedish" | "sv" | "swe" => swedish_stemmer::stem,
        "tamil" | "ta" | "tam" => tamil_stemmer::stem,
        "turkish" | "tr" | "tur" => turkish_stemmer::stem,
        "yiddish" | "yi" | "yid" => yiddish_stemmer::stem,
        _ => return None,
    };

    Some(stem)
}
