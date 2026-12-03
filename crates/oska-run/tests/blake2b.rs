// SPDX-License-Identifier: Apache-2.0
//! `std.blake2b` (#1018): BLAKE2b in Oska, the hash Argon2id needs. Every
//! helper that runs a program also runs it natively on Linux and compares
//! (`common/mod.rs`), so each known answer holds on both backends. The
//! vectors are RFC 7693's appendix A example, the BLAKE2 project's
//! published keyed known answers (key `00..3f`, input `00..n-1`), and
//! digests of other lengths and of inputs around the 128-byte block,
//! computed with Python's `hashlib.blake2b`, an independent
//! implementation.

mod common;

use common::{assert_runs, run_fake};

const ABC: &str = "ba80a53f981c4d0d6a2797b69f12f6e94c212f14685ac4b74b12bb6fdbffa2d17d87c5392aab792dc252d5de4533cc9518d38aa8dbf1925ab92386edd4009923";
const EMPTY: &str = "786a02f742015903c6c6fd852552d272912f4740e15847618a86e217f71f5419d25e1031afee585313896444934eb04b903a685b1448b755d56f701afe9be2ce";
const KEYED_EMPTY: &str = "10ebb67700b1868efb4417987acf4690ae9d972fb7a590c2f02871799aaa4786b5e996e8f0f4eb981fc214b005f42d2ff4233499391653df7aefcbc13fc51568";
const KEYED_255: &str = "142709d62e28fcccd0af97fad0f8465b971e82201dc51070faa0372aa43e92484be1c1e73ba10906d5d1853db6a4106e0a7bf9800d373d6dee2d46d62ef2a461";

/// Helpers every program has: `counting(n)` is the bytes `0, 1, .. n - 1`
/// (wrapping at 256), and `shown` prints a digest or the error's text.
const HELPERS: &str = r#"use std.blake2b

fn counting(n: Int) -> Bytes {
    var out = Bytes.new()
    for i in 0..n {
        out.push((i % 256).to_u8())
    }
    out
}

fn shown(result: Result<Bytes, blake2b.Blake2bError>) -> String {
    match result {
        Ok(digest) => digest.to_hex()
        Err(e) => e.to_string()
    }
}

fn shown_keyed(result: Result<Secret<Bytes>, blake2b.Blake2bError>) -> String {
    match result {
        Ok(digest) => digest.expose().to_hex()
        Err(e) => e.to_string()
    }
}
"#;

fn program(body: &str) -> String {
    format!("{HELPERS}\nfn main(io: Stdout) -> Result<(), IoError> {{\n{body}\n    Ok(())\n}}\n")
}

fn lines(items: &[&str]) -> String {
    items.iter().map(|l| format!("{l}\n")).collect()
}

#[test]
fn rfc_7693_example_and_the_empty_input() {
    let src = program(
        "    io.println(shown(blake2b.hash(\"abc\".to_bytes(), 64)))?\n    \
         io.println(shown(blake2b.hash(Bytes.new(), 64)))?",
    );
    assert_runs(&src, &[], &lines(&[ABC, EMPTY]));
}

#[test]
fn keyed_known_answers() {
    let src = program(
        "    let key = Secret.new(counting(64))\n    \
         io.println(shown_keyed(blake2b.hash_keyed(key, Bytes.new(), 64)))?\n    \
         io.println(shown_keyed(blake2b.hash_keyed(key, counting(255), 64)))?",
    );
    assert_runs(&src, &[], &lines(&[KEYED_EMPTY, KEYED_255]));
}

const LENGTHS: &str = "[0, 1, 3, 127, 128, 129, 255, 256, 257, 1000]";

#[test]
fn block_boundary_inputs_and_digest_lengths() {
    let src = program(&format!(
        "    for n in {LENGTHS} {{\n        for o in [64, 32, 1] {{\n            \
         io.println(shown(blake2b.hash(counting(n), o)))?\n        }}\n    }}"
    ));
    assert_runs(&src, &[], &lines(&UNKEYED));
}

#[test]
fn keyed_block_boundary_inputs_and_key_lengths() {
    let src = program(&format!(
        "    for k in [64, 32, 1] {{\n        let key = Secret.new(counting(k))\n        \
         for n in {LENGTHS} {{\n            for o in [64, 20] {{\n                \
         io.println(shown_keyed(blake2b.hash_keyed(key, counting(n), o)))?\n            }}\n        }}\n    }}"
    ));
    assert_runs(&src, &[], &lines(&KEYED));
}

#[test]
fn an_empty_key_is_no_key() {
    let src = program(
        "    let key = Secret.new(Bytes.new())\n    for n in [0, 5, 128, 200] {\n        \
         io.println(shown_keyed(blake2b.hash_keyed(key, counting(n), 48)))?\n    }",
    );
    assert_runs(&src, &[], &lines(&EMPTY_KEY));
}

#[test]
fn a_bad_digest_length_or_key_is_refused_with_an_error() {
    let src = program(
        "    let key = Secret.new(counting(64))\n    \
         io.println(shown(blake2b.hash(\"abc\".to_bytes(), 0)))?\n    \
         io.println(shown(blake2b.hash(\"abc\".to_bytes(), 65)))?\n    \
         io.println(shown(blake2b.hash(\"abc\".to_bytes(), -1)))?\n    \
         io.println(shown(blake2b.hash(\"abc\".to_bytes(), 9223372036854775807)))?\n    \
         io.println(shown_keyed(blake2b.hash_keyed(key, \"abc\".to_bytes(), 0)))?\n    \
         io.println(shown_keyed(blake2b.hash_keyed(key, \"abc\".to_bytes(), 65)))?\n    \
         io.println(shown_keyed(blake2b.hash_keyed(Secret.new(counting(65)), \"abc\".to_bytes(), 64)))?\n    \
         io.println(shown_keyed(blake2b.hash_keyed(Secret.new(counting(1000)), Bytes.new(), 32)))?",
    );
    let length = "the BLAKE2b digest length is not 1 to 64 bytes";
    let key = "the BLAKE2b key is longer than 64 bytes";
    assert_runs(
        &src,
        &[],
        &lines(&[length, length, length, length, length, length, key, key]),
    );
}

#[test]
fn the_error_kinds_can_be_matched() {
    let src = program(
        "    let a = match blake2b.hash(Bytes.new(), 0) {\n        Ok(_) => \"ok\"\n        \
         Err(blake2b.Blake2bError.InvalidOutputLength) => \"length\"\n        \
         Err(blake2b.Blake2bError.InvalidKeyLength) => \"key\"\n    }\n    io.println(a)?",
    );
    let outcome = run_fake(&src, &[]);
    assert!(outcome.diagnostics.is_empty(), "{outcome:#?}");
    assert_eq!(outcome.stdout, "length\n");
}

const UNKEYED: [&str; 30] = [
    "786a02f742015903c6c6fd852552d272912f4740e15847618a86e217f71f5419d25e1031afee585313896444934eb04b903a685b1448b755d56f701afe9be2ce",
    "0e5751c026e543b2e8ab2eb06099daa1d1e5df47778f7787faab45cdf12fe3a8",
    "2e",
    "2fa3f686df876995167e7c2e5d74c4c7b6e48f8068fe0e44208344d480f7904c36963e44115fe3eb2a3ac8694c28bcb4f5a0f3276f2e79487d8219057a506e4b",
    "03170a2e7597b7b7e3d84c05391d139a62b157e78786d8c082f29dcf4c111314",
    "a1",
    "40a374727302d9a4769c17b5f409ff32f58aa24ff122d7603e4fda1509e919d4107a52c57570a6d94e50967aea573b11f86f473f537565c66f7039830a85d186",
    "3d8c3d594928271f44aad7a04b177154806867bcf918e1549c0bc16f9da2b09b",
    "a6",
    "b6292669ccd38d5f01caae96ba272c76a879a45743afa0725d83b9ebb26665b731f1848c52f11972b6644f554c064fa90780dbbbf3a89d4fc31f67df3e5857ef",
    "f2fe67ff342e21b8f45e8f2e0bcd1d9243245d50ee6c78042e9c491388791c72",
    "86",
    "2319e3789c47e2daa5fe807f61bec2a1a6537fa03f19ff32e87eecbfd64b7e0e8ccff439ac333b040f19b0c4ddd11a61e24ac1fe0f10a039806c5dcc0da3d115",
    "c3582f71ebb2be66fa5dd750f80baae97554f3b015663c8be377cfcb2488c1d1",
    "f4",
    "f59711d44a031d5f97a9413c065d1e614c417ede998590325f49bad2fd444d3e4418be19aec4e11449ac1a57207898bc57d76a1bcf3566292c20c683a5c4648f",
    "f7f3c46ba2564ff4c4c162da1f5b605f9f1c4aa6a20652a9f9a337c1a2f5b9c9",
    "c7",
    "5b21c5fd8868367612474fa2e70e9cfa2201ffeee8fafab5797ad58fefa17c9b5b107da4a3db6320baaf2c8617d5a51df914ae88da3867c2d41f0cc14fa67928",
    "1d0850ee9bca0abc9601e9deabe1418fedec2fb6ac4150bd5302d2430f9be943",
    "f7",
    "1ecc896f34d3f9cac484c73f75f6a5fb58ee6784be41b35f46067b9c65c63a6794d3d744112c653f73dd7deb6666204c5a9bfa5b46081fc10fdbe7884fa5cbf8",
    "39a7eb9fedc19aabc83425c6755dd90e6f9d0c804964a1f4aaeea3b9fb599835",
    "31",
    "d8bfe068de0b4f9fa876a3f8024eb9f7b0029fd5dcf251199e065cee89e1a282c8dbf0442f2ade7294ac1c6be19b388dc990c34d8cb79f5f10c54fa813834fda",
    "45f7f084c30bac7cbae2e1963bc6e6b0d8cb227a12927e97fb941d288fb1f9a3",
    "ca",
    "9fe687126e6566313081b43167cbfa0b4f721b45a5afd4076af327765d63a616478ffbd1cd5fbe4033e8638b8bcf8de6b3978b54a30f1d9d8d68fbe66c2b74cf",
    "c636324d47d89f2b2434dc2c994100663fbbaea880ff020fc5de89dd0f77a1ec",
    "99",
];

const KEYED: [&str; 60] = [
    "10ebb67700b1868efb4417987acf4690ae9d972fb7a590c2f02871799aaa4786b5e996e8f0f4eb981fc214b005f42d2ff4233499391653df7aefcbc13fc51568",
    "15efac5a414effae1c5bc667974437c08cb07465",
    "961f6dd1e4dd30f63901690c512e78e4b45e4742ed197c3c5e45c549fd25f2e4187b0bc9fe30492b16b0d0bc4ef9b0f34c7003fac09a5ef1532e69430234cebd",
    "4f41c3b42da77e61ee99b98a2f183a9be2477f8f",
    "33d0825dddf7ada99b0e7e307104ad07ca9cfd9692214f1561356315e784f3e5a17e364ae9dbb14cb2036df932b77f4b292761365fb328de7afdc6d8998f5fc1",
    "1da6545578fa6ff5068e1a183ce781e61f68fb51",
    "76d2d819c92bce55fa8e092ab1bf9b9eab237a25267986cacf2b8ee14d214d730dc9a5aa2d7b596e86a1fd8fa0804c77402d2fcd45083688b218b1cdfa0dcbcb",
    "6c1a503ca29f893587af45d79d138918c9901206",
    "72065ee4dd91c2d8509fa1fc28a37c7fc9fa7d5b3f8ad3d0d7a25626b57b1b44788d4caf806290425f9890a3a2a35a905ab4b37acfd0da6e4517b2525c9651e4",
    "0dd94e242104ca7690c4f97d17e9f9f4caffb5e8",
    "64475dfe7600d7171bea0b394e27c9b00d8e74dd1e416a79473682ad3dfdbb706631558055cfc8a40e07bd015a4540dcdea15883cbbf31412df1de1cd4152b91",
    "f46289ed3ea8e885a92eb9f66895019f02c1e8aa",
    "142709d62e28fcccd0af97fad0f8465b971e82201dc51070faa0372aa43e92484be1c1e73ba10906d5d1853db6a4106e0a7bf9800d373d6dee2d46d62ef2a461",
    "22009cee4a8b604f44f1bfc2bbfcb3a6723f07bf",
    "b72071e096277edebb8ee5134dd3714996307ba3a55aa4733d412abbe28e909e10e57e6fbfb4ef53b3b960518294ff889a90829254412e2a60b85add07a3674f",
    "6e350170bfb6c4ba331ba6d3c25db40395af2916",
    "3a9e68b5a91ccd5de231647907c427b82dcbeaaca7077a71474516d44a6c96a230590534bd9f3bafa8143f8be67b3abce7b6405329664c47c0c22f5f53ac1369",
    "dd2cb9a6fc9aff3a7bfc983c76d5c32a6465408a",
    "3a88309ddbb490799a0ac4f3fb7438f7dc8690baecb44e80748deee739e7757c48fead341f9d8a8f50a849ec1a4c3e1170c16d79b4c182732b44f01af28bbef6",
    "4facec5a95bd880ecfee5b1305614457604a35f1",
    "84bfa69f0d90df7db2a3ee026042988b5bd9caa2320af1f371823dd28351202f8e6277c40c050711c8dd4e2c1ac30c34c9aed0bddd468b031287fe872675e0cc",
    "6fc1ea081256429020c89c3df5eac0b2a384d570",
    "f4c355c61fb4a9611cf08ae53a06f57e25c6e9c3bb7a8818b9539dc4b4e6d7054b62999bbef5212dea9103a2c4e44d6504659d60b504553ad1173c02c4553afd",
    "31e3d9d54e72d80b2b3bd76b827a1dfb562f794c",
    "2346d2f70d774641a330c2a050bae000985fb90a6619c5512d609c0531b769710d92b80cf9a544cbdee6d2ab51fc8b6cc1839245fb63e074409dec7c0dc330c9",
    "7fc4b44e2b00083d135404a6afbb783a3b0028e0",
    "902eae7287d52952c286bad5fc8cf04e599ec4d362427194729d39d67544c912c0666412d34de227b2ad98c75c37dfde7d1976a7f15a123ba272025f2431c439",
    "421620cc2fb597c0edea40792613131ec196c4ad",
    "0c8c43ef7468fe60c754fb1cea2b2d9f96a1c24b992d7222ae867cf3339d050b58e413b443d90ae11427ecd336d455f91afdac1ec5f819c65bf4b5572497f8f9",
    "c18a7f04599d0686a1e1b3fadc3c7f9adf907031",
    "774f51754d4be896394ea0700cbc8b2dac62b56af7465665139a79bf6255aff1a3a40e3497ebab96d5a7e8813614c63054078d601d2206ebc8fa29422a377490",
    "71a67381f752662efdf7e174e5561f032369612f",
    "0cea916812cf434b1a2d1f117fb0533085f1f664682b62266ee6ad54a431d114d1101f4405303285a406547a6ca2d264c0531caa2ec0b3f6a99fba80116041fe",
    "0eab26c28ef8498f445141112d3297aa81f358fd",
    "0f320509ad9f25f7f20071c99f0858d167c3a62c0de57c1535185a68c1ca1c6e0fc4f60c43e1b43d28e4c7a1cf6b174ef15bb553d4a7d05bae158115d088a03c",
    "e4dce927ea3e66453a18837bf921b52823c6fa24",
    "6552910e070558a8147dd7197a0cc3bbbb9773b43a73ae4026e1c21b466e9d3bb2d71b7c4f4231f3f80e6ad075654d049422dd7db2ae9f8a15240ce22e1779d1",
    "e07fc62e93bbf794a277e0dc15a178eb4a2233a0",
    "caa3ed224a4f7698ce93971d3c32722091f3591645eb36e5d77473e98854164f70f451d080e8fc56149424c53ea38c1f223da09043fd7cab865791fc9af3192a",
    "0f28505424d6c97b6a2b80f13f60d0d8b7e42fef",
    "aaf42280524929171e417e77be67f9edec3a8461bbe7b5c2bd1d9a3d0928f1dbbd1f6600bb866b72f0e3b3e22282c145f69873a3d250ddc43c423685d1247657",
    "05faeadf331d6184ad08b5c2bdb7ab8ed694892a",
    "a6ad642d4ffb1cdc17b8efdd39671d01c7b41cdf3ad939210ccb12195b3576ad6d2e4fc5ff1375f8473d9773ee3f8635077bd17ce92ec93eb35b676e8e0c939b",
    "ca7a6e19994f3c8f3d21a28b2e2ecbee9eb9de06",
    "e14360c6075f4a96bbf00654dec0eabc94ef2d65219fdb4860b512ec9a01d2cdccb1e39ecf1fae8663bf1f4d1833058bd6660e1d6da533c41c9fe1fef4bb616f",
    "908301ce1129083e34be0f8e17ef57701aa35e31",
    "cb4b1108c16b4c2a00b1fc8a618a9cd4330b0401e4a183b7bf5bbae3bcd33747fcc1897a27cbf1756540d017f0509287b6faf768112edcc403a93cb7bcbc74a1",
    "ff9f790755f4de83461be82e6ef80f0b258e95b3",
    "b07f675ab398c23ab572ea83737e839b85ba31ab01935ca458f5095117ee95c4f766e8b31e6dba16691a4f77e31698f2b8b0f47c4cc068f2bb3fe504f3ebc301",
    "687a54231c5b6c30226adb1e85be5da85f4dbffa",
    "572fff566ced41735637490978cb145569ea38b2b0afe097f433026fcf1d14a6ecc9101e0f103415b9f4b97cc42781ca10eb5e641c8c5832bfa92dc24bfc3880",
    "38568af622ef7f461914df826bda2db3d4f6dda7",
    "e749f04e6e947e70137841108447298e6dba52ed1cc9df162aa2b7f8ee6f76775a8e24b05ab45ed47322f576149a4cae3c991e555c1eb252231b16fdadc1f270",
    "b724965ed5a09546abccd2631d835fa95e8c542f",
    "3e74d0e41b525081a2b59a4188510db0316ec216bf616391616979c2ece3ffcd7a1a26991ff999d7392b91676229e7f90d27a4fcf99954e9ab3c11aa2742d9e9",
    "df30a0c57b7a9f08ee671c428562433a59f1a86c",
    "6c9914d17d9a4de45dd6217f53851da484daf9a28bac475cf59d2b53116d1074d26183b22ca0b52359911126ae335b662695d80364a5645df8e9fd9eef824e87",
    "d353589ac5f78a07126a95f0127a2c30dc8abc5d",
    "6612ac4b4c327199e540799c8927a718ee5af853a020975619787676a6cae1943f0ed8f016cca35a84f20e3a9abc283b91808aa660ff68ee88b5679eec94fbd0",
    "fdf388eb5e6fb3ee43b72b12eaa18cc8532d86a2",
];

const EMPTY_KEY: [&str; 4] = [
    "b32811423377f52d7862286ee1a72ee540524380fda1724a6f25d7978c6fd3244a6caf0498812673c5e05ef583825100",
    "3b1db9196f040256579dab7044e829ff12d49c0062f65a99307286a03a43e08962cc65b431edeafdece0fac3f637081d",
    "a2c2acf7ce4079c02b7f38e2ef33bff531a31a7c7effe712c5348b4d616c0cba9b152679317984ec632d0c70eb11eece",
    "c3fb89d604f306fc6ee2aafebefbf69d26b21dbbdc055166858d527a4501ff479894b533398334379c182ad6747bd1af",
];
