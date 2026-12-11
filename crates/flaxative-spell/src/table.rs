//! The original's dictionary table, copied from `fork:fluxer_desktop/src/main/SpellcheckDictionaries.ts`:
//! the 39 `dictionary-*` packages (version, and size and SHA-256 of `index.aff` and `index.dic`)
//! and the 43 language tags that map to them. The dictionary store checks every file against
//! this table before it is used.

/// One file of a package: its size in bytes and its SHA-256, lowercase hex.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FileSpec {
    pub size: u64,
    pub sha256: &'static str,
}

/// One `dictionary-*` package: an `index.aff`/`index.dic` pair at a fixed version.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Package {
    /// The npm name, `dictionary-en`.
    pub name: &'static str,
    pub version: &'static str,
    pub aff: FileSpec,
    pub dic: FileSpec,
}

/// A language the user can pick: its tag, the package that checks it and its names.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Language {
    pub tag: &'static str,
    /// `Package::name` of the dictionary.
    pub package: &'static str,
    /// The English name, `German`.
    pub display_name: &'static str,
    /// The name in the language itself, `Deutsch`.
    pub native_name: &'static str,
}

/// The 39 packages, in the original's order.
pub const PACKAGES: [Package; 39] = [
    Package {
        name: "dictionary-be",
        version: "1.0.0",
        aff: FileSpec {
            size: 23242,
            sha256: "301c4e76780ed2e0dd67459e2ba266b60e6adf49e7fcbd59cae1a1f5e4ba156c",
        },
        dic: FileSpec {
            size: 1747153,
            sha256: "d8b436fadd97d2faaf41b7aa45679b63db41ab4ec3b284df8e04382b2912e06e",
        },
    },
    Package {
        name: "dictionary-bg",
        version: "2.0.0",
        aff: FileSpec {
            size: 58189,
            sha256: "cb6bfc56d6b1e70c812061086d7ec5ad6aaf6d35acd927a035f1cee0188ea477",
        },
        dic: FileSpec {
            size: 1566242,
            sha256: "44408b1ee50301e8f9a133b0ec92565bb8be49818c444d91821876d447f58906",
        },
    },
    Package {
        name: "dictionary-ca",
        version: "3.0.0",
        aff: FileSpec {
            size: 49922,
            sha256: "bfc7d8412c9450ec63e00d13f2153191a11d04868b14d51cf6c50eace71efdb2",
        },
        dic: FileSpec {
            size: 2876608,
            sha256: "e272aeff4b2d1a92b428a22b52c685292d04936e34dfe7786e27539175cbef2e",
        },
    },
    Package {
        name: "dictionary-cs",
        version: "4.0.0",
        aff: FileSpec {
            size: 112714,
            sha256: "175e02acb4786042a9c87e3cb6d3746e3a5b3079752118c2d4f0bb2c756ce72b",
        },
        dic: FileSpec {
            size: 3648134,
            sha256: "bbc0a495671c29337279182799e171c173a21ae8968c89dd0fb7c713b40c7832",
        },
    },
    Package {
        name: "dictionary-da",
        version: "6.0.0",
        aff: FileSpec {
            size: 81584,
            sha256: "cb5ef704de0ab8575c883c97981d5d242260c7ebe47b28c15c205443aca15976",
        },
        dic: FileSpec {
            size: 3719300,
            sha256: "9a12345e1881c96f18cc460dbd062e47509571d5f2a2a9bf041da169856dc19e",
        },
    },
    Package {
        name: "dictionary-de",
        version: "3.0.0",
        aff: FileSpec {
            size: 19199,
            sha256: "57fdd1b16aac2131003c91e0cf2a488becb970382a402a9ce089307301cb3ef0",
        },
        dic: FileSpec {
            size: 1118194,
            sha256: "b5c781a0cf6f285fb6b9b8ab02fbea104b987104a1efdda8a835837e89e3ec77",
        },
    },
    Package {
        name: "dictionary-el",
        version: "4.0.0",
        aff: FileSpec {
            size: 20058,
            sha256: "5d2e3580af6d3523ac4470335a4b05968e59dddc58e1a7f2b260c81342e80063",
        },
        dic: FileSpec {
            size: 19421967,
            sha256: "f08daefb302600beb1b345e4fd77f4ecf6617aa080a72efe6ae7eec0ad5b2ac7",
        },
    },
    Package {
        name: "dictionary-en",
        version: "4.0.0",
        aff: FileSpec {
            size: 3086,
            sha256: "8ae1f19d4840d957728ad90555d5a8dff6cc5c046279c95ff0c00fc0a0136c7b",
        },
        dic: FileSpec {
            size: 551762,
            sha256: "f0b1a234bd178bdd01875b2a392a9647f888b8fe879f79c52aae62c2759b3647",
        },
    },
    Package {
        name: "dictionary-en-gb",
        version: "3.0.0",
        aff: FileSpec {
            size: 3086,
            sha256: "8ae1f19d4840d957728ad90555d5a8dff6cc5c046279c95ff0c00fc0a0136c7b",
        },
        dic: FileSpec {
            size: 552106,
            sha256: "869fe17ba4ee4b5401c60a666ee2d6a3dcc237f460b7294435df1cc6a799aa57",
        },
    },
    Package {
        name: "dictionary-eo",
        version: "2.0.0",
        aff: FileSpec {
            size: 16322,
            sha256: "a668bb25baccb39a758692a94325c47195a70fe723fe9875d1b3a3b4545412a5",
        },
        dic: FileSpec {
            size: 382137,
            sha256: "75b09812254cd6b49c2849ed3b92f1c252117906f5a2ce281d25e1798c437ac1",
        },
    },
    Package {
        name: "dictionary-es",
        version: "4.0.0",
        aff: FileSpec {
            size: 167135,
            sha256: "892039d59db11d747061b81c3a92a52d48ba0e055b5835af1943cbd3c2fba85b",
        },
        dic: FileSpec {
            size: 706202,
            sha256: "907f786a8ceb3456722b20ad91dd4dbe99c5c16e45015ea63155e36f26b06d2c",
        },
    },
    Package {
        name: "dictionary-et",
        version: "2.0.0",
        aff: FileSpec {
            size: 240016,
            sha256: "f568a1003d9d49d377e87e35a4b712a243b4490ef0647992c85169d46ed948e3",
        },
        dic: FileSpec {
            size: 4457441,
            sha256: "237ff31093ec03c7f992919b8e7c9a4d3df90cdef9859edab571ebff42c9f5e8",
        },
    },
    Package {
        name: "dictionary-eu",
        version: "4.0.0",
        aff: FileSpec {
            size: 2729393,
            sha256: "ba68948c642828c80e5b5fc7ea19876bd38ce6f874f4453c662395adca8fef2a",
        },
        dic: FileSpec {
            size: 2303418,
            sha256: "2f046ed070c11f9dc6f502577462bdc11a0966be50e0d9750823922a22d9e948",
        },
    },
    Package {
        name: "dictionary-fa",
        version: "2.0.0",
        aff: FileSpec {
            size: 5440,
            sha256: "dba0980816354ad969aa46dda0c040eeebda4a9381be331e17eae8647a2a1e1c",
        },
        dic: FileSpec {
            size: 2575990,
            sha256: "314f31e059994f26e8016c834b14dfd10f74834b3f623a6040265b8f2a9dddab",
        },
    },
    Package {
        name: "dictionary-fo",
        version: "3.0.0",
        aff: FileSpec {
            size: 170213,
            sha256: "6e459e5a3346ee0b7ad3ddc98dd0a412226060c6e7be6e096cfdf039f877b491",
        },
        dic: FileSpec {
            size: 1716099,
            sha256: "3b62983af6b5c093e2ec020ff35869cc3068167e7cc7f8cc9585456a6b1368db",
        },
    },
    Package {
        name: "dictionary-fr",
        version: "3.0.0",
        aff: FileSpec {
            size: 199870,
            sha256: "05a735d34c912e4e381ff08ee7c747923ccf5cf9dca81d8467982fa1ca51c2b7",
        },
        dic: FileSpec {
            size: 1229133,
            sha256: "984e933237bc1224a48f42828233be9b03228260ef67aa8e2bdddcd03a26230d",
        },
    },
    Package {
        name: "dictionary-gl",
        version: "3.0.0",
        aff: FileSpec {
            size: 1159910,
            sha256: "e2abc4122548c5f9e914fbbbcbebad3486b1492ac352fef72b95be93e32a0617",
        },
        dic: FileSpec {
            size: 8636406,
            sha256: "ca5f8d735a13225c1dabab042ddac8c58fd5e820ffba807ba8024d0fa0a68170",
        },
    },
    Package {
        name: "dictionary-he",
        version: "2.0.0",
        aff: FileSpec {
            size: 78883,
            sha256: "e115a0a5014d17a8e904f9d4a67d7992039b396c5fa031eb036a13bf63dfb037",
        },
        dic: FileSpec {
            size: 5688111,
            sha256: "9bd95042a927e13ab422231e355caa8a7018456e7c49b889f2e6c62ddb5a0552",
        },
    },
    Package {
        name: "dictionary-hr",
        version: "2.0.0",
        aff: FileSpec {
            size: 96099,
            sha256: "230a7f0ca65159ecf8f3eea4afd79f7436415e83129b1d6b2424892074d8194d",
        },
        dic: FileSpec {
            size: 732589,
            sha256: "fb436f3a758cd4faf9ef4cd5c2e6e2a1e3abe535ee183095a2f59fd18dad0731",
        },
    },
    Package {
        name: "dictionary-hu",
        version: "3.0.0",
        aff: FileSpec {
            size: 807730,
            sha256: "625a5fb8bf77cf1a4d73288883b8abeff4753f736579a35ec285088fb9098d2c",
        },
        dic: FileSpec {
            size: 3114250,
            sha256: "b6bda85603bb293de53b6deed5043771b1a61958f76e09aa8058c26e563f63e1",
        },
    },
    Package {
        name: "dictionary-is",
        version: "2.0.0",
        aff: FileSpec {
            size: 309734,
            sha256: "0168050c64a369c55b5aeb61f9dfe484d2aa7512d78bb3fa36779ea24b467c50",
        },
        dic: FileSpec {
            size: 2454138,
            sha256: "8447594fd7eb1d6d43725c4ca49b00d3f00c4c4f3ac2f2b6dfe3f56eb211d280",
        },
    },
    Package {
        name: "dictionary-it",
        version: "2.0.0",
        aff: FileSpec {
            size: 70020,
            sha256: "5770cd3e16d494c045b4a9a4a9fcd7962577e642d0384a7129c020a12cdd2c79",
        },
        dic: FileSpec {
            size: 1295754,
            sha256: "b1348fbdb6f441ea9dd7e33b2cfcb96ead39ccd5e48bf894972774cd5aa86abb",
        },
    },
    Package {
        name: "dictionary-ko",
        version: "2.0.0",
        aff: FileSpec {
            size: 11094418,
            sha256: "7b8930ce1357691591a3c38afc9cba787ec6dce0e30d0438bd156c4b4c94dbdf",
        },
        dic: FileSpec {
            size: 2864525,
            sha256: "ea275b5fe256925a95f9192a173f7c3d3c2480fa748371c64b89d7e0cc531b1d",
        },
    },
    Package {
        name: "dictionary-lt",
        version: "2.0.0",
        aff: FileSpec {
            size: 99714,
            sha256: "79c6f8304490d1c8b27ec93e509b2f635d9bb21d45a2d41c15162b18c8ff897c",
        },
        dic: FileSpec {
            size: 1181184,
            sha256: "a751750b040623cf408cf1a3b6f6336141b55ac9519e54068dbeaa52eb395ccd",
        },
    },
    Package {
        name: "dictionary-lv",
        version: "2.0.0",
        aff: FileSpec {
            size: 130475,
            sha256: "a11f646c6905d6c96f3218ada4a6cf84129c9e6169720ac1a17f1707940a2890",
        },
        dic: FileSpec {
            size: 1844831,
            sha256: "bf7d054e28bc5e44df19410f3ed9d5fd8d6a4d8c051676650388c4e8d65c3148",
        },
    },
    Package {
        name: "dictionary-nb",
        version: "3.0.0",
        aff: FileSpec {
            size: 17381,
            sha256: "515a1e5f32ffa555d253c827830420dc5bb1d9a59ea9f720729acb0874c6a8c3",
        },
        dic: FileSpec {
            size: 5349724,
            sha256: "e97fdf7f441b3c46e1d0761a8ad25fa1883d0977d70ea8cb04751cb1c47fa10e",
        },
    },
    Package {
        name: "dictionary-nl",
        version: "2.0.0",
        aff: FileSpec {
            size: 46732,
            sha256: "b430d9cf5f4170d9e5072397927e1402b34aa877d1f4c8fbc00dab6370d87312",
        },
        dic: FileSpec {
            size: 2489166,
            sha256: "be192fdc36efd39dde0fb9a5a113143e0a906782e81ed68a74a710edced378d0",
        },
    },
    Package {
        name: "dictionary-pl",
        version: "2.0.0",
        aff: FileSpec {
            size: 268824,
            sha256: "de7b54a8fa37562d58b481cf3d87a63e3dcc2d74021f6403eb0e4f5df9ecc225",
        },
        dic: FileSpec {
            size: 4683579,
            sha256: "74b6155391025419967c26913541b55b36d58e80b1028037d4a0b8ddcb18d0b7",
        },
    },
    Package {
        name: "dictionary-pt",
        version: "4.0.0",
        aff: FileSpec {
            size: 979789,
            sha256: "a9f3621b94eb4d6838474bf9982027758e77dcb248815f49409b1a4a477dbd27",
        },
        dic: FileSpec {
            size: 4477692,
            sha256: "32e2edd83541d58613bcc83ef731a79aadf85ed57e977a16c6b5f711a7a36cee",
        },
    },
    Package {
        name: "dictionary-pt-pt",
        version: "2.0.0",
        aff: FileSpec {
            size: 95089,
            sha256: "975a209fcc892cb382fa5f34a28c391a39668661ce373ae071287809c5fcae24",
        },
        dic: FileSpec {
            size: 1475328,
            sha256: "fcac21564163586df74ba88cde362bb75560548b35bcaa780558c8f97f43de04",
        },
    },
    Package {
        name: "dictionary-ro",
        version: "3.0.0",
        aff: FileSpec {
            size: 55040,
            sha256: "3ee127a667bdec829faee546ae32033e8f10f7c63117f9b572ef03ad9df2b76b",
        },
        dic: FileSpec {
            size: 2202394,
            sha256: "c26a9356f598a0ae89e7be650f6bdd9ba70acce66b41d7ab14c0c68639b6ed33",
        },
    },
    Package {
        name: "dictionary-ru",
        version: "3.0.0",
        aff: FileSpec {
            size: 71236,
            sha256: "38ce7d4af78e211e9bafe4bf7e3d6a2c420591136cb738ec6648f8fdf6524cd7",
        },
        dic: FileSpec {
            size: 3473191,
            sha256: "f6047416a0204adbecf3a451b874ec8a97ee37e2cbc714466ef04d8dbcc0d6fc",
        },
    },
    Package {
        name: "dictionary-sk",
        version: "2.0.0",
        aff: FileSpec {
            size: 99298,
            sha256: "a79dc992b849aa2355db38eea9c4722239993639d77bc81c9c1aa79f213e723c",
        },
        dic: FileSpec {
            size: 3502147,
            sha256: "b6cdb6fb512c44881cc91329aea0b179840f5f9a3e6cb024c2ab8547f96f5d94",
        },
    },
    Package {
        name: "dictionary-sl",
        version: "3.0.0",
        aff: FileSpec {
            size: 15054,
            sha256: "511043a4f9c64a966599e3d53fa1f4e9a172a87de4a7a0c2cf327098a3a605d1",
        },
        dic: FileSpec {
            size: 3084448,
            sha256: "5bac615dbd301ddbefbdaafdae242a89e46605916d77958df22778e770a95b9e",
        },
    },
    Package {
        name: "dictionary-sr",
        version: "4.0.0",
        aff: FileSpec {
            size: 1296,
            sha256: "10e11edbd55742975f0720b26a2b6669187e9b91fabc5063ee81f0db2f73279f",
        },
        dic: FileSpec {
            size: 4447970,
            sha256: "8bdbbe464f20a5a600ccad1ff0257883c42bb6170a55440d45b4b39e002f433a",
        },
    },
    Package {
        name: "dictionary-sv",
        version: "4.0.0",
        aff: FileSpec {
            size: 18581,
            sha256: "ff8ddb979daa9f128e7489ece5edd666ada7af787933221543b7cecb2b3ed478",
        },
        dic: FileSpec {
            size: 2344199,
            sha256: "540ff8d0d9b05aae66dd919625d3a0bd25026d1e157027e6602e5dd11a07b645",
        },
    },
    Package {
        name: "dictionary-tr",
        version: "2.0.0",
        aff: FileSpec {
            size: 240814,
            sha256: "6a390c79b054ad427cf9a6bf6de43463953cc1918e7f727e9dd4ebd4f9702f42",
        },
        dic: FileSpec {
            size: 9117192,
            sha256: "dc1d8f7724f4aefd117274678de431e4ea1765f2e02e6983b6ca48cbf5a7fc7c",
        },
    },
    Package {
        name: "dictionary-uk",
        version: "4.0.0",
        aff: FileSpec {
            size: 203526,
            sha256: "cd22837ffdbf96d57f3f7c5702f37f9069eb480cb3078668b32e1c69b0549fc1",
        },
        dic: FileSpec {
            size: 8448957,
            sha256: "38fc49e64b54f7154a045edfd6e51f47ed4cb1e33c013a0e6de942713a82e199",
        },
    },
    Package {
        name: "dictionary-vi",
        version: "3.0.0",
        aff: FileSpec {
            size: 1081,
            sha256: "0d836ebf1d4f1e9964d931fbb76464b24037b71995c73784166a07c43e2a7ae5",
        },
        dic: FileSpec {
            size: 39858,
            sha256: "9c56725b43e66de33d28aac8e58124e38247c8b2be34a8469b3113169110256c",
        },
    },
];

/// The 43 tags, in the original's order (`BUNDLED_DICTIONARIES`, `SpellcheckDictionaries.ts:293-339`).
pub const LANGUAGES: [Language; 43] = [
    Language {
        tag: "be",
        package: "dictionary-be",
        display_name: "Belarusian",
        native_name: "Беларуская",
    },
    Language {
        tag: "bg",
        package: "dictionary-bg",
        display_name: "Bulgarian",
        native_name: "Български",
    },
    Language {
        tag: "ca",
        package: "dictionary-ca",
        display_name: "Catalan",
        native_name: "Català",
    },
    Language {
        tag: "cs",
        package: "dictionary-cs",
        display_name: "Czech",
        native_name: "Čeština",
    },
    Language {
        tag: "da",
        package: "dictionary-da",
        display_name: "Danish",
        native_name: "Dansk",
    },
    Language {
        tag: "de",
        package: "dictionary-de",
        display_name: "German",
        native_name: "Deutsch",
    },
    Language {
        tag: "el",
        package: "dictionary-el",
        display_name: "Greek",
        native_name: "Ελληνικά",
    },
    Language {
        tag: "en",
        package: "dictionary-en",
        display_name: "English (US)",
        native_name: "English (US)",
    },
    Language {
        tag: "en-US",
        package: "dictionary-en",
        display_name: "English (US)",
        native_name: "English (US)",
    },
    Language {
        tag: "en-GB",
        package: "dictionary-en-gb",
        display_name: "English (UK)",
        native_name: "English (UK)",
    },
    Language {
        tag: "eo",
        package: "dictionary-eo",
        display_name: "Esperanto",
        native_name: "Esperanto",
    },
    Language {
        tag: "es",
        package: "dictionary-es",
        display_name: "Spanish",
        native_name: "Español",
    },
    Language {
        tag: "et",
        package: "dictionary-et",
        display_name: "Estonian",
        native_name: "Eesti",
    },
    Language {
        tag: "eu",
        package: "dictionary-eu",
        display_name: "Basque",
        native_name: "Euskara",
    },
    Language {
        tag: "fa",
        package: "dictionary-fa",
        display_name: "Persian",
        native_name: "فارسی",
    },
    Language {
        tag: "fo",
        package: "dictionary-fo",
        display_name: "Faroese",
        native_name: "Føroyskt",
    },
    Language {
        tag: "fr",
        package: "dictionary-fr",
        display_name: "French",
        native_name: "Français",
    },
    Language {
        tag: "gl",
        package: "dictionary-gl",
        display_name: "Galician",
        native_name: "Galego",
    },
    Language {
        tag: "he",
        package: "dictionary-he",
        display_name: "Hebrew",
        native_name: "עברית",
    },
    Language {
        tag: "hr",
        package: "dictionary-hr",
        display_name: "Croatian",
        native_name: "Hrvatski",
    },
    Language {
        tag: "hu",
        package: "dictionary-hu",
        display_name: "Hungarian",
        native_name: "Magyar",
    },
    Language {
        tag: "is",
        package: "dictionary-is",
        display_name: "Icelandic",
        native_name: "Íslenska",
    },
    Language {
        tag: "it",
        package: "dictionary-it",
        display_name: "Italian",
        native_name: "Italiano",
    },
    Language {
        tag: "ko",
        package: "dictionary-ko",
        display_name: "Korean",
        native_name: "한국어",
    },
    Language {
        tag: "lt",
        package: "dictionary-lt",
        display_name: "Lithuanian",
        native_name: "Lietuvių",
    },
    Language {
        tag: "lv",
        package: "dictionary-lv",
        display_name: "Latvian",
        native_name: "Latviešu",
    },
    Language {
        tag: "nb",
        package: "dictionary-nb",
        display_name: "Norwegian Bokmål",
        native_name: "Norsk Bokmål",
    },
    Language {
        tag: "no",
        package: "dictionary-nb",
        display_name: "Norwegian",
        native_name: "Norsk",
    },
    Language {
        tag: "nl",
        package: "dictionary-nl",
        display_name: "Dutch",
        native_name: "Nederlands",
    },
    Language {
        tag: "pl",
        package: "dictionary-pl",
        display_name: "Polish",
        native_name: "Polski",
    },
    Language {
        tag: "pt",
        package: "dictionary-pt",
        display_name: "Portuguese",
        native_name: "Português",
    },
    Language {
        tag: "pt-BR",
        package: "dictionary-pt",
        display_name: "Portuguese (Brazil)",
        native_name: "Português (Brasil)",
    },
    Language {
        tag: "pt-PT",
        package: "dictionary-pt-pt",
        display_name: "Portuguese (Portugal)",
        native_name: "Português (Portugal)",
    },
    Language {
        tag: "ro",
        package: "dictionary-ro",
        display_name: "Romanian",
        native_name: "Română",
    },
    Language {
        tag: "ru",
        package: "dictionary-ru",
        display_name: "Russian",
        native_name: "Русский",
    },
    Language {
        tag: "sk",
        package: "dictionary-sk",
        display_name: "Slovak",
        native_name: "Slovenčina",
    },
    Language {
        tag: "sl",
        package: "dictionary-sl",
        display_name: "Slovenian",
        native_name: "Slovenščina",
    },
    Language {
        tag: "sr",
        package: "dictionary-sr",
        display_name: "Serbian",
        native_name: "Српски",
    },
    Language {
        tag: "sv",
        package: "dictionary-sv",
        display_name: "Swedish",
        native_name: "Svenska",
    },
    Language {
        tag: "sv-SE",
        package: "dictionary-sv",
        display_name: "Swedish",
        native_name: "Svenska",
    },
    Language {
        tag: "tr",
        package: "dictionary-tr",
        display_name: "Turkish",
        native_name: "Türkçe",
    },
    Language {
        tag: "uk",
        package: "dictionary-uk",
        display_name: "Ukrainian",
        native_name: "Українська",
    },
    Language {
        tag: "vi",
        package: "dictionary-vi",
        display_name: "Vietnamese",
        native_name: "Tiếng Việt",
    },
];

/// The language of a tag, as the original's `resolveBundledFor`: the tag itself,
/// case-insensitively (`_` read as `-`), else its base (`de-AT` → `de`).
pub fn language_for(tag: &str) -> Option<&'static Language> {
    let tag = tag.trim().replace('_', "-");
    let exact = LANGUAGES
        .iter()
        .find(|language| language.tag.eq_ignore_ascii_case(&tag));
    exact.or_else(|| {
        let base = tag.split('-').next().unwrap_or_default();
        LANGUAGES
            .iter()
            .find(|language| language.tag.eq_ignore_ascii_case(base))
    })
}

/// The package that checks a tag (`en-US` → `dictionary-en`, `no` → `dictionary-nb`).
pub fn package_for(tag: &str) -> Option<&'static Package> {
    package_named(language_for(tag)?.package)
}

/// A package by its npm name.
pub fn package_named(name: &str) -> Option<&'static Package> {
    PACKAGES.iter().find(|package| package.name == name)
}

/// The language a package checks: `dictionary-pt-pt` → `pt`, `dictionary-en-gb` → `en`.
pub(crate) fn package_language(package: &str) -> &str {
    let rest = package.strip_prefix("dictionary-").unwrap_or(package);
    rest.split('-').next().unwrap_or(rest)
}
