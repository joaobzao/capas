use reqwest::blocking::Client;
use scraper::{Html, Selector};
use serde::Serialize;
use std::collections::HashMap;
use std::fs::{create_dir_all, File};
use std::io::Write;
use std::thread::sleep;
use std::time::Duration;
use indexmap::IndexMap;
use unicode_normalization::UnicodeNormalization;
use base64::Engine;

// A realistic browser User-Agent. SAPO and the international sources serve
// cleanly with it; kept to avoid any bot-shaped-UA filtering.
const USER_AGENT: &str = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";

#[derive(Serialize, Clone)]
struct Capa {
    id: String,
    nome: String,
    url: String,
    #[serde(rename = "lastUpdated")]
    last_updated: String,
}

// Mapeia o slug do SAPO (aria-label) para o id canónico já usado pela app,
// nos casos em que o SAPO usa um slug diferente para o mesmo jornal. Preserva
// a ordem/favoritos dos utilizadores (a app indexa por id). Jornais que o SAPO
// não tem simplesmente deixam de aparecer (sem fonte).
fn canonical_id(aria_label: &str) -> String {
    match aria_label {
        "tal-e-qual" => "tal-qual",
        "actualidad-economiaiberica" => "actualidade-economia-iberica",
        "o-caminhense" => "caminhense",
        "o-carrilhao" => "jornal-o-carrilhao",
        "o-interior" => "jornal-o-interior",
        "as" => "jornal-as",
        other => other,
    }
    .to_string()
}

// SAPO envia a data como DD/MM/YYYY; a app espera YYYY-MM-DD.
fn reformat_date(d: &str) -> String {
    let p: Vec<&str> = d.split('/').collect();
    if p.len() == 3 {
        format!("{}-{}-{}", p[2], p[1], p[0])
    } else {
        String::new()
    }
}

// O edge do SAPO rejeita pedidos de forma intermitente: ora corta a ligação
// (erro de transporte), ora devolve 404 com uma página de erro que é HTML
// perfeitamente válido. Sem verificar o status essa página era parseada como
// "secção sem capas" — falha silenciosa em vez de erro. Daí: status verificado
// e três tentativas com backoff antes de desistir.
fn get_html(client: &Client, url: &str) -> Result<String, String> {
    const TENTATIVAS: u32 = 3;
    let mut ultimo_erro = String::new();

    for tentativa in 1..=TENTATIVAS {
        match client.get(url).header("User-Agent", USER_AGENT).send() {
            Ok(resp) if resp.status().is_success() => match resp.text() {
                Ok(body) => return Ok(body),
                Err(e) => ultimo_erro = format!("falha a ler o corpo: {}", e),
            },
            Ok(resp) => ultimo_erro = format!("HTTP {}", resp.status()),
            Err(e) => ultimo_erro = e.to_string(),
        }

        if tentativa < TENTATIVAS {
            eprintln!("⚠️  {} — tentativa {}/{}: {}", url, tentativa, TENTATIVAS, ultimo_erro);
            sleep(Duration::from_millis(500 * u64::from(tentativa)));
        }
    }

    Err(ultimo_erro)
}

// Extrai as capas de uma secção do SAPO (uma única página HTML estática).
fn fetch_sapo_section(client: &Client, slug: &str) -> Result<Vec<Capa>, String> {
    let url = format!("https://sapo.pt/noticias/jornais/{}", slug);
    let body = get_html(client, &url).map_err(|e| format!("secção SAPO '{}': {}", slug, e))?;
    Ok(parse_sapo_section(&body))
}

fn parse_sapo_section(body: &str) -> Vec<Capa> {
    let doc = Html::parse_document(body);
    let trigger = Selector::parse("a.trigger").unwrap();
    // Redimensionar o thumb do SAPO para ~800px de largura (ver COVER_W/H abaixo).
    let w_re = regex::Regex::new(r"([?&])W=\d+").unwrap();
    let h_re = regex::Regex::new(r"([?&])H=\d+").unwrap();

    let mut capas = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for a in doc.select(&trigger) {
        let el = a.value();
        let (Some(href), Some(label), Some(title)) =
            (el.attr("href"), el.attr("aria-label"), el.attr("data-title"))
        else {
            continue;
        };

        let id = canonical_id(label);
        // Evita duplicados (layouts responsivos podem repetir a mesma capa).
        if !seen.insert(id.clone()) {
            continue;
        }

        // A app usa o mesmo url na grelha e no detalhe. ~800px (webp) é nítido
        // no detalhe mas leve na grelha; a resolução nativa (~1600px, ~550KB)
        // tornava o download demasiado lento, sobretudo com muitas capas.
        const COVER_W: &str = "800";
        const COVER_H: &str = "1200";
        let cover_url = h_re
            .replace(
                &w_re.replace(href, format!("${{1}}W={}", COVER_W)),
                format!("${{1}}H={}", COVER_H),
            )
            .into_owned();

        let last_updated = el.attr("data-date").map(reformat_date).unwrap_or_default();

        capas.push(Capa {
            id,
            nome: title.to_string(),
            url: cover_url,
            last_updated,
        });
    }
    capas
}

// Secções obrigatórias sem uma única capa (ver SECCOES_OPCIONAIS).
fn seccoes_vazias(resultado: &IndexMap<String, Vec<Capa>>) -> Vec<&str> {
    resultado
        .iter()
        .filter(|(secao, capas)| !SECCOES_OPCIONAIS.contains(&secao.as_str()) && capas.is_empty())
        .map(|(secao, _)| secao.as_str())
        .collect()
}

fn slugify(name: &str) -> String {
    name.nfkd()
        .filter(|c| c.is_ascii())
        .collect::<String>()
        .to_lowercase()
        .replace(|c: char| !c.is_alphanumeric(), "-")
        .split('-')
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join("-")
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let client = Client::new();

    // 1-5. Capas portuguesas a partir do SAPO (sapo.pt/noticias/jornais/*).
    //   Substitui o vercapas, que passou a estar atrás da Cloudflare e bloqueia
    //   os IPs de datacenter do CI. O SAPO serve tudo em HTML estático (sem
    //   páginas de detalhe): cada capa é um <a class="trigger"> com href para a
    //   imagem (thumbs.web.sapo.io), aria-label (slug), data-title (nome),
    //   data-date (DD/MM/YYYY) e data-pswp-width/height (resolução nativa).
    let seccoes = [
        ("nacional", "Jornais Nacionais"),
        ("desporto", "Desporto"),
        ("economia", "Economia e Gestão"),
        ("local", "Regionais"),
    ];

    let mut resultado: IndexMap<String, Vec<Capa>> = IndexMap::new();
    for (slug, chave) in seccoes {
        let mut capas = fetch_sapo_section(&client, slug)?;

        // No Desporto, manter A Bola / Record / O Jogo no topo (ordenação
        // estável: os restantes preservam a ordem do SAPO).
        if chave == "Desporto" {
            let ordem = ["A Bola", "Record", "O Jogo"];
            capas.sort_by_key(|c| ordem.iter().position(|&n| n == c.nome).unwrap_or(usize::MAX));
        }

        resultado.insert(chave.to_string(), capas);
        sleep(Duration::from_millis(300));
    }

    // 5a. Revistas, também do SAPO. Ao contrário dos jornais, uma falha aqui não
    //     aborta o run: publica-se sem a secção.
    match fetch_sapo_section(&client, "revistas") {
        Ok(capas) if !capas.is_empty() => {
            let capas = sem_repetidas(capas, &resultado);
            resultado.insert(REVISTAS.to_string(), capas);
        }
        Ok(_) => eprintln!("⚠️  Revistas: página sem capas, a publicar sem a secção"),
        Err(e) => eprintln!("⚠️  Revistas: {} — a publicar sem a secção", e),
    }

    // 5b. O SAPO guarda alguns jornais estrangeiros em resolução muito baixa.
    //     Onde existir a mesma capa em alta resolução nas fontes do Internacional,
    //     trocar. Best-effort: nunca falha o run nem esvazia uma secção.
    upgrade_capas_de_baixa_resolucao(&client, &mut resultado);

    // 5c. Capas em que o SAPO está atrasado: usar o vercapas se tiver mais recente.
    atualizar_com_vercapas(&client, &mut resultado);

    // 5d. Só depois do vercapas é que as datas das revistas são definitivas.
    if let Some(revistas) = resultado.get_mut(REVISTAS) {
        ordenar_mais_recentes_primeiro(revistas);
        println!("📚 Revistas: {} títulos", revistas.len());
    }

    // 6. Buscar capas internacionais (frontpages.com / giornalone.it em alta
    //    resolução, kiosko.net como fallback para os jornais não disponíveis)
    let internacional = fetch_international_covers(&client);
    if !internacional.is_empty() {
        resultado.insert("Internacional".to_string(), internacional);
    }

    // 6b. Guarda de segurança, por secção. O total somado não servia: com os
    //     Regionais cheios (~145) e os Jornais Nacionais a zero o total passava
    //     à vontade e publicávamos um capas.json com a secção principal vazia.
    //     Se o SAPO mudar o HTML e uma secção deixar de dar capas, NÃO gravamos:
    //     saímos com erro para o deploy abortar e manter o último capas.json bom.
    let vazias = seccoes_vazias(&resultado);
    if !vazias.is_empty() {
        eprintln!(
            "❌ Secções sem capas: {} — provável mudança no HTML do SAPO. A abortar sem gravar.",
            vazias.join(", ")
        );
        std::process::exit(1);
    }

    // 7. Guardar JSON
    create_dir_all("public")?;
    let mut file = File::create("public/capas.json")?;
    let json = serde_json::to_string_pretty(&resultado)?;
    file.write_all(json.as_bytes())?;

    println!("✅ Gerado: public/capas.json com sucesso!");
    Ok(())
}

// Jornais estrangeiros cujo original no SAPO é de baixa resolução: o
// thumbs.web.sapo.io nunca amplia, devolve no máximo o tamanho guardado, e para
// estes o SAPO só tem 200-750px de largura (o L'Équipe e o Tuttosport chegam a
// 200px, ilegíveis no detalhe). As mesmas capas existem a 1200px+ nas fontes
// que já usamos no Internacional. Chave: id canónico (ver canonical_id).
//
// Só entram aqui jornais verificados um a um como sendo a MESMA publicação —
// p.ex. o frontpages tem "Le Figaro" mas não o suplemento "Le Figaro Sport", e
// das quatro edições do Mundo Deportivo só a principal tem equivalente.
fn fonte_alternativa(id: &str) -> Option<Source> {
    let source = match id {
        // Desporto
        "l-equipe" => Source::Kiosko { country: "fr", paper: "l_equip" },
        "tuttosport" => Source::FrontPages { domain: GN, path: "/prima-pagina-tuttosport/" },
        "superdeporte" => Source::FrontPages { domain: FP, path: "/superdeporte/" },
        "il-romanista" => Source::FrontPages { domain: GN, path: "/prima-pagina-il-romanista/" },
        "ole-argentina" => Source::Kiosko { country: "ar", paper: "ole" },
        "gazzetta-dello-sport" => Source::Kiosko { country: "it", paper: "gazzetta_sport" },
        "mundo-deportivo" => Source::FrontPages { domain: FP, path: "/mundo-deportivo/" },
        "corriere-dello-sport" => {
            Source::FrontPages { domain: GN, path: "/prima-pagina-corriere-dello-sport/" }
        }
        // Economia e Gestão
        "la-tribune" => Source::FrontPages { domain: FP, path: "/la-tribune/" },
        // Atenção: o SAPO tem dois "El Economista" — o espanhol (este) e o
        // mexicano (id "el-economista"), que não tem fonte alternativa.
        "el-economista-spain" => Source::FrontPages { domain: FP, path: "/el-economista/" },
        "expansion" => Source::FrontPages { domain: FP, path: "/expansion/" },
        "cinco-dias" => Source::Kiosko { country: "es", paper: "5dias" },
        "valor-economico" => Source::FrontPages { domain: FP, path: "/valor-economico/" },
        _ => return None,
    };
    Some(source)
}

// Troca a capa do SAPO pela versão em alta resolução, quando existe. Best-effort:
// qualquer falha deixa ficar a do SAPO, que é de baixa qualidade mas é válida.
fn upgrade_capas_de_baixa_resolucao(client: &Client, resultado: &mut IndexMap<String, Vec<Capa>>) {
    let mut trocadas = 0;
    let mut tentadas = 0;

    for capa in resultado.values_mut().flatten() {
        let Some(source) = fonte_alternativa(&capa.id) else {
            continue;
        };
        tentadas += 1;

        let Some((url, data)) = resolve_source(client, &source) else {
            eprintln!("⚠️  {}: fonte alternativa indisponível, fica a do SAPO", capa.id);
            continue;
        };

        // Nunca trocar atualidade por nitidez: se a fonte alternativa ainda não
        // publicou a capa de hoje, a do SAPO (mais recente) é a melhor escolha.
        if !melhor_data(&data, &capa.last_updated) {
            eprintln!(
                "ℹ️  {}: alternativa é de {} e o SAPO tem {}, fica a do SAPO",
                capa.id, data, capa.last_updated
            );
            continue;
        }

        capa.url = url;
        capa.last_updated = data;
        trocadas += 1;
    }

    println!("🔍 Alta resolução: {} de {} capas substituídas", trocadas, tentadas);
}

// Datas em YYYY-MM-DD comparam-se lexicograficamente.
fn melhor_data(alternativa: &str, sapo: &str) -> bool {
    alternativa >= sapo
}

const REVISTAS: &str = "Revistas";

// Secções best-effort: a falta delas não impede a publicação dos jornais.
const SECCOES_OPCIONAIS: [&str; 2] = ["Internacional", REVISTAS];

// A app indexa por id: um título não pode aparecer em duas secções.
fn sem_repetidas(capas: Vec<Capa>, resultado: &IndexMap<String, Vec<Capa>>) -> Vec<Capa> {
    capas
        .into_iter()
        .filter(|c| !resultado.values().flatten().any(|outra| outra.id == c.id))
        .collect()
}

// Ordenação estável; datas em YYYY-MM-DD comparam-se lexicograficamente.
fn ordenar_mais_recentes_primeiro(capas: &mut [Capa]) {
    capas.sort_by(|a, b| b.last_updated.cmp(&a.last_updated));
}

const VERCAPAS: &str = "https://www.vercapas.com";

// Slug do vercapas → id canónico. Só publicações verificadas como sendo a mesma.
fn vercapas_id(slug: &str) -> String {
    match slug {
        "lequipe" => "l-equipe".to_string(),
        "jornal-marca" => "marca".to_string(),
        "meios-e-publicidade" => "meios-publicidade".to_string(),
        "economia-e-financas" => "economia-financas".to_string(),
        "jornal-proenca" => "jornal-de-proenca".to_string(),
        "jornal-o-ericeira" => "o-ericeira".to_string(),
        "traco-arquitectura-e-design" => "traco-arquitectura-e-design-inactive".to_string(),
        "caca-e-caes-de-caca" => "caca-caes-de-caca".to_string(),
        "tv-revista-cm" => "boa-onda-cm".to_string(),
        outro => canonical_id(outro),
    }
}

// A homepage do vercapas lista todas as publicações com a data da última capa:
// <a title="Nome - YYYY-MM-DD" href=".../capa/slug.html">.
// Devolve id canónico → (slug do vercapas, data).
fn parse_vercapas_indice(body: &str) -> HashMap<String, (String, String)> {
    let doc = Html::parse_document(body);
    let link = Selector::parse(r#"a[title][href*="/capa/"]"#).unwrap();
    let slug_re = regex::Regex::new(r"/capa/([a-z0-9-]+)\.html$").unwrap();
    let data_re = regex::Regex::new(r" - (\d{4}-\d{2}-\d{2})$").unwrap();

    doc.select(&link)
        .filter_map(|a| {
            let slug = slug_re.captures(a.value().attr("href")?)?[1].to_string();
            let data = data_re.captures(a.value().attr("title")?.trim())?[1].to_string();
            Some((vercapas_id(&slug), (slug, data)))
        })
        .collect()
}

// Imagem grande (e a sua data) na página de detalhe. A página traz também
// miniaturas (/th/) e capas de outras publicações, que são ignoradas.
fn parse_vercapas_capa(body: &str, slug: &str) -> Option<(String, String)> {
    let doc = Html::parse_document(body);
    let img = Selector::parse("img[src]").unwrap();
    let data_re = regex::Regex::new(r"-(\d{4}-\d{2}-\d{2})-").unwrap();
    let pasta = format!("/covers/{}/", slug);

    doc.select(&img)
        .filter_map(|i| i.value().attr("src"))
        .filter(|src| src.starts_with("https://") && src.contains(&pasta) && !src.contains("/th/"))
        .find_map(|src| Some((src.to_string(), data_re.captures(src)?[1].to_string())))
}

fn vercapas_mais_recente(vercapas: &str, atual: &str, hoje: &str) -> bool {
    !atual.is_empty() && vercapas > atual && vercapas <= hoje
}

// O SAPO às vezes atrasa-se: troca pela capa do vercapas sempre que esta seja
// MAIS RECENTE. O critério não é "não é de hoje" porque a maioria dos títulos é
// semanal ou mensal. Best-effort: o vercapas está atrás da Cloudflare e pode
// bloquear-nos; qualquer falha deixa ficar a capa que já tínhamos.
fn atualizar_com_vercapas(client: &Client, resultado: &mut IndexMap<String, Vec<Capa>>) {
    const MAX_FALHAS: u32 = 3;

    let indice = match get_html(client, &format!("{}/", VERCAPAS)) {
        Ok(body) => parse_vercapas_indice(&body),
        Err(e) => {
            eprintln!("⚠️  vercapas indisponível, ficam as capas do SAPO: {}", e);
            return;
        }
    };
    if indice.is_empty() {
        eprintln!("⚠️  vercapas sem capas reconhecíveis (bloqueio ou HTML novo?), ficam as do SAPO");
        return;
    }

    let hoje = chrono::Local::now().format("%Y-%m-%d").to_string();
    let mut trocadas = 0;
    let mut falhas = 0;

    for capa in resultado.values_mut().flatten() {
        let Some((slug, data)) = indice.get(&capa.id) else {
            continue;
        };
        if !vercapas_mais_recente(data, &capa.last_updated, &hoje) {
            continue;
        }

        sleep(Duration::from_millis(300));
        let nova = get_html(client, &format!("{}/capa/{}.html", VERCAPAS, slug))
            .ok()
            .and_then(|body| parse_vercapas_capa(&body, slug))
            .filter(|(_, d)| vercapas_mais_recente(d, &capa.last_updated, &hoje))
            .filter(|(url, _)| image_exists(client, url));

        let Some((url, data)) = nova else {
            eprintln!("⚠️  {}: falha a obter a capa do vercapas, fica a do SAPO", capa.id);
            falhas += 1;
            // Provável bloqueio: não insistir nem atrasar a publicação.
            if falhas >= MAX_FALHAS {
                eprintln!("⚠️  vercapas: {} falhas, a desistir", falhas);
                break;
            }
            continue;
        };

        println!("🔁 {}: {} → {} (vercapas)", capa.id, capa.last_updated, data);
        capa.url = url;
        capa.last_updated = data;
        trocadas += 1;
    }

    println!("🔁 vercapas: {} capas mais recentes do que no SAPO", trocadas);
}

// Where a given international cover is sourced from. frontpages.com and its
// Italian sibling giornalone.it serve 1200px WebP covers behind the same
// base64-obfuscated `/g/` URL scheme; kiosko.net is the fallback for papers
// frontpages.com doesn't carry (The Daily Telegraph, Daily Mail, WSJ).
const FP: &str = "https://www.frontpages.com";
const GN: &str = "https://www.giornalone.it";

enum Source {
    // `domain` e.g. "https://www.frontpages.com", `path` e.g. "/el-pais/"
    FrontPages { domain: &'static str, path: &'static str },
    // kiosko.net `country`/`paper` slugs, no width suffix (960px original)
    Kiosko { country: &'static str, paper: &'static str },
}

fn fetch_international_covers(client: &Client) -> Vec<Capa> {
    // Display names are kept byte-for-byte identical to preserve each cover's
    // `id = slugify(nome)`, which the app persists for ordering/favorites.
    let papers = vec![
        ("El País", Source::FrontPages { domain: FP, path: "/el-pais/" }),
        ("The Daily Telegraph", Source::Kiosko { country: "uk", paper: "daily_telegraph" }),
        ("Daily Mail", Source::Kiosko { country: "uk", paper: "daily_mail" }),
        ("Financial Times", Source::FrontPages { domain: FP, path: "/financial-times/" }),
        ("Corriere della Sera", Source::FrontPages { domain: GN, path: "/prima-pagina-corriere-della-sera/" }),
        ("La Gazzetta dello Sport", Source::FrontPages { domain: FP, path: "/la-gazzetta-dello-sport/" }),
        ("The New York Times", Source::FrontPages { domain: FP, path: "/the-new-york-times/" }),
        ("Washington Post", Source::FrontPages { domain: FP, path: "/the-washington-post/" }),
        ("The Wall Street Journal", Source::Kiosko { country: "us", paper: "wsj" }),
        ("Folha de S.Paulo", Source::FrontPages { domain: FP, path: "/folha-de-s-paulo/" }),
    ];

    let mut covers = Vec::new();

    for (display_name, source) in &papers {
        let resolved = resolve_source(client, source);

        if let Some((url, last_updated)) = resolved {
            covers.push(Capa {
                id: slugify(display_name),
                nome: display_name.to_string(),
                url,
                last_updated,
            });
        }
    }

    println!("🌍 Internacional: {} de {} capas encontradas", covers.len(), papers.len());
    covers
}

fn resolve_source(client: &Client, source: &Source) -> Option<(String, String)> {
    match source {
        Source::FrontPages { domain, path } => fetch_frontpages_cover(client, domain, path),
        Source::Kiosko { country, paper } => fetch_kiosko_cover(client, country, paper),
    }
}

// Resolve a cover from a frontpages.com-family page: first candidate image that
// actually exists.
fn fetch_frontpages_cover(client: &Client, domain: &str, path: &str) -> Option<(String, String)> {
    let page_url = format!("{}{}", domain, path);
    sleep(Duration::from_millis(300));

    // Mesma razão do SAPO: status verificado e com tentativas. Aqui a falha não
    // é fatal — o Internacional é best-effort e só perde este jornal.
    let html = get_html(client, &page_url)
        .map_err(|e| eprintln!("⚠️  {}: {}", page_url, e))
        .ok()?;

    let capa = candidatos_frontpages(&html, domain, path)
        .into_iter()
        .find(|url| image_exists(client, url))
        .map(|url| {
            let last_updated = date_from_slash_path(&url);
            (url, last_updated)
        });
    if capa.is_none() {
        eprintln!("⚠️  {}: página sem capa reconhecível (o HTML mudou?)", page_url);
    }
    capa
}

// Candidate image URLs, best first. The full-res `/g/` image is base64-encoded in
// an inline script, either as an absolute URL ("https://…" → "aHR0c…", since
// Dec 2026 on img.giornalone.it) or as a bare path ("/g/…" → "L2cv…"). We anchor
// on the encoded payload, so how the `atob` call is written doesn't matter. The
// un-obfuscated `@2x` thumbnail is the fallback. Pages also carry other papers'
// covers, so the file name must start with this paper's slug.
fn candidatos_frontpages(html: &str, domain: &str, path: &str) -> Vec<String> {
    let slug = path.trim_matches('/').trim_start_matches("prima-pagina-");
    let absoluto = |u: &str| {
        if u.starts_with('/') { format!("{}{}", domain, u) } else { u.to_string() }
    };

    let b64_re = regex::Regex::new(r"(?:aHR0c|L2cv)[A-Za-z0-9+/=]+").unwrap();
    let full_re = regex::Regex::new(&format!(
        r"^(?:https://[a-z0-9.-]+)?/g/\d{{4}}/\d{{2}}/\d{{2}}/{}-[a-z0-9]+\.webp$",
        regex::escape(slug)
    ))
    .unwrap();
    let thumb_re = regex::Regex::new(&format!(
        r"(?:https://[a-z0-9.-]+)?/t/\d{{4}}/\d{{2}}/\d{{2}}/{}-[a-z0-9]+@2x\.webp",
        regex::escape(slug)
    ))
    .unwrap();

    let full = b64_re
        .find_iter(html)
        .filter_map(|m| base64::engine::general_purpose::STANDARD.decode(m.as_str()).ok())
        .filter_map(|bytes| String::from_utf8(bytes).ok())
        .find(|u| full_re.is_match(u));
    let thumb = thumb_re.find(html).map(|m| m.as_str().to_string());

    full.iter().chain(thumb.iter()).map(|u| absoluto(u)).collect()
}

// Resolve a cover from kiosko.net's no-suffix original (960px), trying today
// then yesterday.
fn fetch_kiosko_cover(client: &Client, country: &str, paper: &str) -> Option<(String, String)> {
    let today = chrono::Local::now().date_naive();
    let yesterday = today - chrono::Duration::days(1);

    for date in &[today, yesterday] {
        let url = format!(
            "https://img.kiosko.net/{}/{}/{}.jpg",
            date.format("%Y/%m/%d"),
            country,
            paper
        );

        sleep(Duration::from_millis(300));

        if image_exists(client, &url) {
            return Some((url, date.format("%Y-%m-%d").to_string()));
        }
    }

    None
}

// Cheap existence check: a single-byte ranged GET, accepting 200 or 206.
fn image_exists(client: &Client, url: &str) -> bool {
    client
        .get(url)
        .header("User-Agent", "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36")
        .header("Range", "bytes=0-0")
        .send()
        .map(|resp| {
            let status = resp.status();
            status.is_success() || status.as_u16() == 206
        })
        .unwrap_or(false)
}

// Extract YYYY-MM-DD from a `/g/YYYY/MM/DD/...` or `/t/YYYY/MM/DD/...` path.
fn date_from_slash_path(path: &str) -> String {
    regex::Regex::new(r"/(\d{4})/(\d{2})/(\d{2})/")
        .unwrap()
        .captures(path)
        .map(|c| format!("{}-{}-{}", &c[1], &c[2], &c[3]))
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn capa_exemplo() -> Capa {
        Capa {
            id: "publico".to_string(),
            nome: "Público".to_string(),
            url: "https://thumbs.web.sapo.io/?W=800".to_string(),
            last_updated: "2026-08-24".to_string(),
        }
    }

    // Uma âncora igual às que o SAPO serve, com o thumb em resolução nativa.
    fn ancora(label: &str, title: &str) -> String {
        format!(
            r#"<a class="trigger" href="https://thumbs.web.sapo.io/?W=1600&H=2400&epic=abc"
               aria-label="{label}" data-title="{title}" data-date="24/08/2026"></a>"#
        )
    }

    #[test]
    fn parse_extrai_capa_e_redimensiona_para_800px() {
        let capas = parse_sapo_section(&ancora("publico", "Público"));

        assert_eq!(capas.len(), 1);
        assert_eq!(capas[0].id, "publico");
        assert_eq!(capas[0].nome, "Público");
        assert_eq!(capas[0].last_updated, "2026-08-24");
        assert_eq!(capas[0].url, "https://thumbs.web.sapo.io/?W=800&H=1200&epic=abc");
    }

    // Quando o SAPO rejeita o pedido devolve uma página de erro: HTML válido,
    // sem um único <a class="trigger">. É indistinguível de "secção sem capas",
    // e é por isso que a guarda por secção existe.
    #[test]
    fn pagina_de_rejeicao_do_sapo_nao_produz_capas() {
        let capas = parse_sapo_section("<html><body><h1>SAPO</h1></body></html>");

        assert!(capas.is_empty());
    }

    // Servidor de teste: responde `respostas` em sequência, uma por ligação.
    fn servidor(respostas: Vec<&'static str>) -> String {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        std::thread::spawn(move || {
            for (stream, resposta) in listener.incoming().zip(respostas) {
                let mut stream = stream.unwrap();
                let mut buf = [0u8; 1024];
                let _ = std::io::Read::read(&mut stream, &mut buf);
                let _ = stream.write_all(resposta.as_bytes());
            }
        });
        format!("http://{}/", addr)
    }

    // Uma falha transitória do SAPO (ligação cortada, 5xx) chegou a esvaziar
    // uma secção inteira num run real. Tem de voltar a tentar.
    #[test]
    fn get_html_volta_a_tentar_apos_falha_transitoria() {
        let url = servidor(vec![
            "HTTP/1.1 503 Service Unavailable\r\nContent-Length: 0\r\n\r\n",
            "HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok",
        ]);

        assert_eq!(get_html(&Client::new(), &url), Ok("ok".to_string()));
    }

    #[test]
    fn guarda_deteta_seccao_portuguesa_vazia() {
        let mut resultado: IndexMap<String, Vec<Capa>> = IndexMap::new();
        resultado.insert("Jornais Nacionais".to_string(), Vec::new());
        resultado.insert("Desporto".to_string(), vec![capa_exemplo()]);

        assert_eq!(seccoes_vazias(&resultado), vec!["Jornais Nacionais"]);
    }

    // O Internacional é best-effort (fontes de terceiros, sem contrato); ficar
    // vazio não deve impedir a publicação das capas portuguesas.
    #[test]
    fn guarda_ignora_internacional_vazio() {
        let mut resultado: IndexMap<String, Vec<Capa>> = IndexMap::new();
        resultado.insert("Jornais Nacionais".to_string(), vec![capa_exemplo()]);
        resultado.insert("Internacional".to_string(), Vec::new());

        assert!(seccoes_vazias(&resultado).is_empty());
    }

    // O SAPO guarda estes dois a 200px de largura; sem fonte alternativa a capa
    // fica ilegível no detalhe.
    #[test]
    fn jornais_de_baixa_resolucao_tem_fonte_alternativa() {
        for id in ["l-equipe", "tuttosport", "superdeporte", "mundo-deportivo"] {
            assert!(fonte_alternativa(id).is_some(), "{} sem fonte alternativa", id);
        }
    }

    // Só a edição principal do Mundo Deportivo tem equivalente no frontpages; as
    // regionais são outras capas e não podem ser substituídas pela principal.
    #[test]
    fn edicoes_sem_equivalente_ficam_no_sapo() {
        for id in [
            "mundo-deportivo-gipuzkoa",
            "mundo-deportivo-atletico",
            "le-figaro-sport",
            "el-economista",
            "publico",
        ] {
            assert!(fonte_alternativa(id).is_none(), "{} não devia ser substituído", id);
        }
    }

    // Uma capa mais nítida mas de ontem é pior do que a de hoje: a fonte
    // alternativa só ganha se estiver tão atualizada como o SAPO.
    #[test]
    fn alternativa_desatualizada_nao_substitui_o_sapo() {
        assert!(melhor_data("2026-08-28", "2026-08-28"));
        assert!(melhor_data("2026-08-29", "2026-08-28"));
        assert!(!melhor_data("2026-08-27", "2026-08-28"));
    }

    // O frontpages/giornalone passou (dez/2026) a codificar o URL absoluto da
    // imagem, noutro host, em vez do caminho "/g/...".
    #[test]
    fn frontpages_extrai_url_absoluto_codificado() {
        let html = r#"<script>var u=atob('aHR0cHM6Ly9pbWcuZ2lvcm5hbG9uZS5pdC9nLzIwMjYvMTIvMjcvZWwtcGFpcy0wMDAxMjhibHc3Z2k3LndlYnA=');</script>"#;

        assert_eq!(
            candidatos_frontpages(html, FP, "/el-pais/"),
            vec!["https://img.giornalone.it/g/2026/12/27/el-pais-000128blw7gi7.webp"]
        );
    }

    #[test]
    fn frontpages_continua_a_aceitar_caminho_relativo() {
        let b64 = base64::engine::general_purpose::STANDARD.encode("/g/2026/12/17/el-pais-abc123.webp");

        assert_eq!(
            candidatos_frontpages(&format!("atob('{b64}')"), FP, "/el-pais/"),
            vec!["https://www.frontpages.com/g/2026/12/17/el-pais-abc123.webp"]
        );
    }

    // A primeira miniatura da página do El País é a do El Mundo: o fallback tem
    // de escolher a do próprio jornal, ou nenhuma.
    #[test]
    fn frontpages_miniatura_so_do_proprio_jornal() {
        let outro = r#"<img srcset="https://img.giornalone.it/t/2026/12/26/el-mundo-231100ar4@2x.webp 2x">"#;
        let certo = r#"<img srcset="https://img.giornalone.it/t/2026/12/27/corriere-della-sera-030530xln@2x.webp 2x">"#;

        assert!(candidatos_frontpages(outro, FP, "/el-pais/").is_empty());
        assert_eq!(
            candidatos_frontpages(&format!("{outro}{certo}"), GN, "/prima-pagina-corriere-della-sera/"),
            vec!["https://img.giornalone.it/t/2026/12/27/corriere-della-sera-030530xln@2x.webp"]
        );
    }

    #[test]
    fn vercapas_indice_da_slug_e_data_por_id_canonico() {
        let indice = parse_vercapas_indice(
            r#"<a title="Jornal Record - 2026-12-27" href="https://www.vercapas.com/capa/record.html"></a>
               <a title="Marca - 2026-12-27" href="https://www.vercapas.com/capa/jornal-marca.html"></a>
               <a title="Contactos" href="https://www.vercapas.com/contactos.html"></a>"#,
        );

        assert_eq!(indice.len(), 2);
        assert_eq!(indice["record"], ("record".to_string(), "2026-12-27".to_string()));
        assert_eq!(indice["marca"], ("jornal-marca".to_string(), "2026-12-27".to_string()));
    }

    // A página de detalhe também tem miniaturas de outras publicações.
    #[test]
    fn vercapas_detalhe_da_a_imagem_grande_do_proprio_jornal() {
        let html = r#"
            <img data-src="https://imgs.vercapas.com/covers/caras/2026/th/caras-2026-10-12-c9.jpg" src="https://imgs.vercapas.com/images/grey.gif">
            <img src="https://imgs.vercapas.com/covers/visao/2026/th/visao-2026-12-23-ab.jpg">
            <img src="https://imgs.vercapas.com/covers/visao/2026/visao-2026-12-23-ab.jpg">"#;

        assert_eq!(
            parse_vercapas_capa(html, "visao"),
            Some((
                "https://imgs.vercapas.com/covers/visao/2026/visao-2026-12-23-ab.jpg".to_string(),
                "2026-12-23".to_string()
            ))
        );
        assert_eq!(parse_vercapas_capa(html, "caras"), None);
    }

    #[test]
    fn vercapas_so_ganha_se_for_mais_recente() {
        let hoje = "2026-12-27";
        assert!(vercapas_mais_recente("2026-12-23", "2026-12-16", hoje));
        assert!(!vercapas_mais_recente("2026-12-23", "2026-12-23", hoje));
        assert!(!vercapas_mais_recente("2026-12-23", "2026-12-26", hoje));
        // Data futura é erro da fonte; data do SAPO desconhecida não se compara.
        assert!(!vercapas_mais_recente("2027-12-23", "2026-12-26", hoje));
        assert!(!vercapas_mais_recente("2026-12-23", "", hoje));
    }

    fn capa(id: &str, data: &str) -> Capa {
        Capa { id: id.to_string(), last_updated: data.to_string(), ..capa_exemplo() }
    }

    // As Revistas são um extra: não podem impedir a publicação dos jornais.
    #[test]
    fn guarda_ignora_revistas_vazias() {
        let mut resultado: IndexMap<String, Vec<Capa>> = IndexMap::new();
        resultado.insert("Jornais Nacionais".to_string(), vec![capa_exemplo()]);
        resultado.insert(REVISTAS.to_string(), Vec::new());

        assert!(seccoes_vazias(&resultado).is_empty());
    }

    // O SAPO lista a Viajar e a Teste Saúde em Economia e em Revistas. A app
    // indexa por id, por isso cada uma só pode aparecer numa secção.
    #[test]
    fn revistas_nao_repetem_titulos_de_outras_seccoes() {
        let mut resultado: IndexMap<String, Vec<Capa>> = IndexMap::new();
        resultado.insert("Economia e Gestão".to_string(), vec![capa("viajar", "2026-10-08")]);

        let revistas = sem_repetidas(
            vec![capa("viajar", "2026-10-08"), capa("lux", "2026-12-23")],
            &resultado,
        );

        assert_eq!(revistas.iter().map(|c| c.id.as_str()).collect::<Vec<_>>(), vec!["lux"]);
    }

    #[test]
    fn revistas_mais_recentes_primeiro() {
        let mut capas = vec![
            capa("antiga", "2022-12-20"),
            capa("lux", "2026-12-23"),
            capa("maria", "2026-12-23"),
            capa("fugas", "2026-12-26"),
        ];

        ordenar_mais_recentes_primeiro(&mut capas);

        assert_eq!(
            capas.iter().map(|c| c.id.as_str()).collect::<Vec<_>>(),
            vec!["fugas", "lux", "maria", "antiga"]
        );
    }
}
