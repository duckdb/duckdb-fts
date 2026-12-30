use proptest::prelude::*;

use super::*;

fn stemmer(name: &str) -> Stemmer {
    // Not offered by name, but generated like the others
    if name == "lovins" {
        return Stemmer {
            algorithm: algorithms::lovins_stemmer::stem,
            env: SnowballEnv::create(),
        };
    }

    Stemmer::new(name).unwrap()
}

fn all_algorithms() -> impl Iterator<Item = &'static str> {
    algorithm_names().iter().copied().chain(["lovins"])
}

#[test]
fn stems_known_words() {
    for (name, word, stem) in STEMS {
        assert_eq!(stemmer(name).stem(word), *stem, "{name}: {word}");
    }
}

#[test]
fn known_words_cover_every_algorithm() {
    for name in all_algorithms() {
        assert!(STEMS.iter().any(|(n, word, stem)| *n == name && word != stem), "{name}");
    }
}

#[test]
fn a_stemmer_can_be_reused() {
    for name in all_algorithms() {
        let mut reused = stemmer(name);

        for (_, word, _) in STEMS {
            assert_eq!(reused.stem(word), stemmer(name).stem(word), "{name}: {word}");
        }
        assert_eq!(reused.stem(""), "", "{name}");
    }
}

#[test]
fn language_codes_are_aliases() {
    let aliases = [
        ("en", "english"),
        ("eng", "english"),
        ("de", "german"),
        ("ger", "german"),
        ("deu", "german"),
        ("esl", "spanish"),
        ("pers", "persian"),
        ("hy", "armenian"),
        ("kraaij_pohlmann", "dutch"),
    ];

    for (alias, name) in aliases {
        for (_, word, stem) in STEMS.iter().filter(|(n, ..)| *n == name) {
            assert_eq!(stemmer(alias).stem(word), *stem, "{alias}: {word}");
        }
    }
}

#[test]
fn unknown_names_are_rejected() {
    let unknown = [
        "",
        "none",
        "lovins",
        "English",
        "ENGLISH",
        "EN",
        "english ",
        " english",
        "englis",
        "german2",
        "english\0",
        "e",
    ];

    for name in unknown {
        assert!(Stemmer::new(name).is_none(), "{name:?}");
    }
}

#[test]
fn names_are_sorted_and_accepted() {
    let names = algorithm_names();

    assert_eq!(names.len(), 36);
    assert!(names.is_sorted());
    assert!(names.iter().all(|name| Stemmer::new(name).is_some()));
}

fn word() -> impl Strategy<Value = String> {
    let known = prop::sample::select(STEMS).prop_map(|(_, word, _)| word.to_string());
    let part = prop_oneof![any::<String>(), "[a-zA-Z'\0\u{301}]{0,12}", known];

    prop::collection::vec(part, 0..4).prop_map(|parts| parts.concat())
}

proptest! {
    #[test]
    fn no_algorithm_panics(words in prop::collection::vec(word(), 1..4)) {
        for name in all_algorithms() {
            let mut reused = stemmer(name);

            for word in &words {
                let mut fresh = stemmer(name);

                prop_assert_eq!(reused.stem(word), fresh.stem(word));
            }
        }
    }
}

// Expected stems come from the C version of Snowball
const STEMS: &[(&str, &str, &str)] = &[
    ("arabic", "والكتابات", "والكتابا"),
    ("arabic", "المدرسة", "مدرس"),
    ("arabic", "يكتبون", "يكتب"),
    ("arabic", "استخدامات", "استخداما"),
    ("arabic", "كتاب", "كتاب"),
    ("armenian", "գրքերը", "գրքերը"),
    ("armenian", "մարդկանց", "մարդկ"),
    ("armenian", "աշխատանքային", "աշխատանքայ"),
    ("armenian", "բարեկամություն", "բարեկամությ"),
    ("basque", "etxeetara", "etxe"),
    ("basque", "liburuak", "liburu"),
    ("basque", "zuhaitzarekin", "zuhaitza"),
    ("basque", "ikasleentzat", "ikasle"),
    ("catalan", "cançons", "cançon"),
    ("catalan", "treballadors", "treball"),
    ("catalan", "ràpidament", "rapid"),
    ("catalan", "caminàvem", "camin"),
    ("catalan", "intel·ligència", "intel.lig"),
    ("czech", "knihovnami", "knihovn"),
    ("czech", "nejkrásnější", "nejkrásnějš"),
    ("czech", "studentovi", "student"),
    ("czech", "městech", "měst"),
    ("danish", "undersøgelserne", "undersøg"),
    ("danish", "hurtigste", "hurt"),
    ("danish", "løbende", "løb"),
    ("danish", "kvindernes", "kvind"),
    ("danish", "gudløst", "gudløs"),
    ("dutch", "lichamelijkheden", "lichamelijk"),
    ("dutch", "gevaarlijke", "gevaarlijk"),
    ("dutch", "geworden", "wor"),
    ("dutch", "kinderen", "kinder"),
    ("dutch", "huizen", "huis"),
    ("dutch_porter", "lichamelijkheden", "licham"),
    ("dutch_porter", "gevaarlijke", "gevar"),
    ("dutch_porter", "geworden", "geword"),
    ("dutch_porter", "kinderen", "kinder"),
    ("dutch_porter", "huizen", "huiz"),
    ("english", "running", "run"),
    ("english", "generalizations", "general"),
    ("english", "flies", "fli"),
    ("english", "skis", "ski"),
    ("english", "o'clock's", "o'clock"),
    ("english", "yielding", "yield"),
    ("english", "happily", "happili"),
    ("esperanto", "lernejoj", "lernej"),
    ("esperanto", "malgranda", "malgrand"),
    ("esperanto", "parolantojn", "parolant"),
    ("esperanto", "hundon", "hund"),
    ("estonian", "raamatutest", "raama"),
    ("estonian", "inimestele", "inimes"),
    ("estonian", "õpilased", "õpilase"),
    ("estonian", "majadega", "maja"),
    ("finnish", "taloissa", "talo"),
    ("finnish", "kirjastoissamme", "kirjasto"),
    ("finnish", "edeltäjiinsä", "edeltäj"),
    ("finnish", "juoksevat", "juoksev"),
    ("french", "continuellement", "continuel"),
    ("french", "chevaux", "cheval"),
    ("french", "mangeaient", "mang"),
    ("french", "majestueusement", "majestu"),
    ("french", "qu'elle", "elle"),
    ("german", "aufeinanderfolgenden", "aufeinanderfolg"),
    ("german", "häuser", "haus"),
    ("german", "straßen", "strass"),
    ("german", "kategorischen", "kategor"),
    ("german", "bücher", "buch"),
    ("greek", "παιδιά", "πα"),
    ("greek", "βιβλιοθήκες", "βιβλιοθηκ"),
    ("greek", "ΑΝΘΡΩΠΟΥΣ", "ανθρωπ"),
    ("greek", "γράφοντας", "γραφ"),
    ("hindi", "लड\u{93c}कियो\u{902}", "लड\u{93c}क"),
    ("hindi", "किताब\u{947}\u{902}", "किताब"),
    ("hindi", "जाऊ\u{902}गा", "ज"),
    ("hindi", "पढ\u{93c}ना", "पढ\u{93c}"),
    ("hungarian", "házakban", "ház"),
    ("hungarian", "könyveinkkel", "könyv"),
    ("hungarian", "megfelelőségét", "megfelelőség"),
    ("hungarian", "barátokkal", "barát"),
    ("indonesian", "mempermainkannya", "main"),
    ("indonesian", "perpustakaan", "pustaka"),
    ("indonesian", "bukunya", "buku"),
    ("indonesian", "berlari", "lari"),
    ("irish", "leabharlanna", "leabharlanna"),
    ("irish", "n-athair", "athair"),
    ("irish", "bhfuinneog", "fuinneog"),
    ("irish", "mhargadh", "marg"),
    ("italian", "abbandonarono", "abbandon"),
    ("italian", "velocemente", "veloc"),
    ("italian", "ragazzi", "ragazz"),
    ("italian", "pronunciandole", "pronunc"),
    ("italian", "gliela", "gliel"),
    ("lithuanian", "mokiniams", "mokin"),
    ("lithuanian", "knygomis", "knyg"),
    ("lithuanian", "gražiausias", "graž"),
    ("lithuanian", "namuose", "nam"),
    ("lovins", "nationally", "nat"),
    ("lovins", "sitting", "sit"),
    ("lovins", "induction", "induc"),
    ("lovins", "rubbing", "rub"),
    ("lovins", "metalized", "metal"),
    ("nepali", "क\u{947}टाहर\u{942}ल\u{947}", "क\u{947}टा"),
    ("nepali", "किताबहर\u{942}", "किताब"),
    ("nepali", "गर\u{94d}दछन\u{94d}", "गर\u{94d}द"),
    ("nepali", "घरमा", "घर"),
    ("norwegian", "undersøkelsene", "undersøk"),
    ("norwegian", "hurtigste", "hurtigst"),
    ("norwegian", "havnedistriktene", "havnedistrikt"),
    ("norwegian", "vennligheten", "venn"),
    ("persian", "کتاب\u{200c}هایشان", "کتابهایش"),
    ("persian", "دانشجویان", "دانشجو"),
    ("persian", "می\u{200c}روند", "رون"),
    ("persian", "بزرگترین", "بزرگ"),
    ("polish", "książkami", "książk"),
    ("polish", "najpiękniejszy", "najpiękn"),
    ("polish", "studentów", "student"),
    ("polish", "pracowaliśmy", "pracow"),
    ("porter", "running", "run"),
    ("porter", "generalizations", "gener"),
    ("porter", "flies", "fli"),
    ("porter", "skis", "ski"),
    ("porter", "relational", "relat"),
    ("porter", "yielding", "yield"),
    ("porter", "happily", "happili"),
    ("portuguese", "rapidamente", "rapid"),
    ("portuguese", "trabalhadores", "trabalh"),
    ("portuguese", "canções", "cançõ"),
    ("portuguese", "falávamos", "fal"),
    ("portuguese", "lógica", "lógic"),
    ("romanian", "copiilor", "cop"),
    ("romanian", "frumuseţea", "frumuseț"),
    ("romanian", "alergau", "alerg"),
    ("romanian", "bibliotecilor", "bibliotec"),
    ("romanian", "muncitoare", "muncit"),
    ("russian", "важнейшими", "важн"),
    ("russian", "читающий", "чита"),
    ("russian", "книгами", "книг"),
    ("russian", "красивейшая", "красив"),
    ("russian", "ёлками", "елк"),
    ("serbian", "књигама", "knjig"),
    ("serbian", "ученицима", "učenik"),
    ("serbian", "ljubavlju", "ljubavlj"),
    ("serbian", "najlepši", "najlepš"),
    ("sesotho", "batho", "tho"),
    ("sesotho", "bangolang", "ngol"),
    ("sesotho", "dibuka", "dibuk"),
    ("sesotho", "rutehile", "ruteh"),
    ("spanish", "rápidamente", "rapid"),
    ("spanish", "bibliotecas", "bibliotec"),
    ("spanish", "cantábamos", "cant"),
    ("spanish", "diciéndoselo", "dic"),
    ("spanish", "chicharrones", "chicharron"),
    ("swedish", "undersökningarna", "undersökning"),
    ("swedish", "snabbaste", "snabb"),
    ("swedish", "flickornas", "flick"),
    ("swedish", "fullt", "fullt"),
    ("swedish", "vänligheten", "vän"),
    ("tamil", "புத\u{bcd}தகங\u{bcd}களை", "புத\u{bcd}தகம\u{bcd}"),
    ("tamil", "ம\u{bbe}ணவர\u{bcd}கள\u{bcd}", "ம\u{bbe}ண"),
    ("tamil", "வ\u{bc0}ட\u{bcd}டிற\u{bcd}கு", "வ\u{bc0}ட\u{bcd}டி"),
    ("tamil", "படித\u{bcd}த\u{bbe}ன\u{bcd}", "படி"),
    ("turkish", "kitaplarımızdan", "kitap"),
    ("turkish", "evlerinde", "ev"),
    ("turkish", "öğretmenlerin", "öğretme"),
    ("turkish", "ankara'nın", "ankar"),
    ("turkish", "geliyorlar", "geliyor"),
    ("yiddish", "ביכער", "ביכ"),
    ("yiddish", "קינדערלעך", "קינדער"),
    ("yiddish", "געגא\u{5b7}נגען", "גײ"),
    ("yiddish", "שרײ\u{5b7}בן", "שרײב"),
];
