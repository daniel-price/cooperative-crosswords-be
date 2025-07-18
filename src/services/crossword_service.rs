extern crate futures;
extern crate serde;

use actix_web::web;
use futures::future;
use itertools::Itertools;
use reqwest::header::{HeaderMap, HeaderValue};
use scraper::Html;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::error::Error;

use uuid::Uuid;

use crate::models::api_models::Cell::{Black, White};
use crate::models::api_models::{Cell, Clue, ClueId, CrosswordDto, Direction};
use crate::models::db_models::Crossword;
use crate::models::errors::AppError;
use crate::models::guardian::{
    GuardianCrossword, GuardianCrosswordData, GuardianDirection, GuardianEntry,
    ObserverCrossword, GuardianCreator, Dimensions, Position, SeparatorLocations,
};
use crate::services::crossword_db_actions::{get_crossword_nos_for_series, store_crosswords};
use crate::services::util::to_human_readable_date;
use crate::DbPool;
use regex::Regex;

type InterimClue = (ClueId, Option<i64>, String);

// Unified crossword type that can represent both Guardian and Observer crosswords
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UnifiedCrossword {
    pub id: String,
    pub number: i64,
    pub name: String,
    pub creator: Option<GuardianCreator>,
    pub date: i64,
    pub web_publication_date: i64,
    pub entries: Vec<GuardianEntry>,
    pub solution_available: bool,
    pub date_solution_available: i64,
    pub dimensions: Dimensions,
    pub crossword_type: String,
    pub pdf: Option<String>,
}

impl From<GuardianCrossword> for UnifiedCrossword {
    fn from(crossword: GuardianCrossword) -> Self {
        Self {
            id: crossword.id,
            number: crossword.number,
            name: crossword.name,
            creator: crossword.creator,
            date: crossword.date,
            web_publication_date: crossword.web_publication_date,
            entries: crossword.entries,
            solution_available: crossword.solution_available,
            date_solution_available: crossword.date_solution_available,
            dimensions: crossword.dimensions,
            crossword_type: crossword.crossword_type,
            pdf: crossword.pdf,
        }
    }
}

impl From<ObserverCrossword> for UnifiedCrossword {
    fn from(crossword: ObserverCrossword) -> Self {
        Self {
            id: crossword.id,
            number: crossword.number,
            name: crossword.name,
            creator: crossword.creator,
            date: crossword.date,
            web_publication_date: crossword.web_publication_date,
            entries: crossword.entries,
            solution_available: crossword.solution_available,
            date_solution_available: crossword.date_solution_available,
            dimensions: crossword.dimensions,
            crossword_type: crossword.crossword_type,
            pdf: crossword.pdf,
        }
    }
}

fn is_observer_series(series: &str) -> bool {
    matches!(series, "speedy" | "everyman")
}

fn get_min_crossword_number(series: &str) -> i64 {
    match series {
        "speedy" => 1542,
        "everyman" => 4097,
        _ => 1, // Guardian series start from 1
    }
}

fn get_crossword_url(series: &str, id: &str) -> String {
    if is_observer_series(series) {
        format!("https://www.observer.co.uk/crosswords/{}/{}", series, id)
    } else {
        format!("https://www.theguardian.com/crosswords/{}/{}", series, id)
    }
}

fn get_series_url(series: &str, page: &i32) -> String {
    if is_observer_series(series) {
        format!("https://www.observer.co.uk/topics/{}?page={}", series, page)
    } else {
        format!("https://www.theguardian.com/crosswords/series/{series}?page={page}")
    }
}

pub async fn scrape_crossword(series: &str, id: String) -> Result<UnifiedCrossword, AppError> {
    let url = get_crossword_url(series, &id);
    println!("Scraping {series} {id}, from url: {url}");
    let document = get_document(url).await?;
    
    if is_observer_series(series) {
        // For Observer crosswords, we'll create a minimal structure since we can't get full data
        create_observer_crossword_stub(&document, &id)
    } else {
        scrape_guardian_crossword(&document, &id)
    }
}

fn scrape_guardian_crossword(document: &Html, id: &str) -> Result<UnifiedCrossword, AppError> {
    let selector = scraper::Selector::parse("[name=CrosswordComponent]")?;
    let element = document.select(&selector).last();
    match element {
        Some(e) => {
            let json = e
                .value()
                .attr("props")
                .map_or(Err("No attribute found".to_string()), Ok)?;
            
            let result: GuardianCrosswordData = serde_json::from_str(json)?;
            Ok(result.data.into())
        }
        None => {
            println!("Failed to scrape Guardian crossword: {id}",);
            Err(AppError::InternalServerError(
                "No crossword found".to_string(),
            ))
        }
    }
}

fn create_observer_crossword_stub(document: &Html, id: &str) -> Result<UnifiedCrossword, AppError> {
    // Extract basic metadata from the page
    let metadata = extract_observer_metadata(document, id)?;
    
    // Create a minimal crossword structure
    // Note: This won't have the full grid or solutions, but it will allow the system to work
    let entries = vec![
        GuardianEntry {
            id: "placeholder-1".to_string(),
            number: 1,
            human_number: "1".to_string(),
            clue: "Observer crossword - full data not available".to_string(),
            direction: GuardianDirection::Across,
            length: 5,
            group: vec![],
            position: Position { x: 0, y: 0 },
            separator_locations: SeparatorLocations { field: vec![] },
            solution: None,
        }
    ];
    
    Ok(UnifiedCrossword {
        id: metadata.id,
        number: metadata.number,
        name: metadata.name,
        creator: metadata.creator,
        date: metadata.date,
        web_publication_date: metadata.web_publication_date,
        entries,
        solution_available: metadata.solution_available,
        date_solution_available: metadata.date_solution_available,
        dimensions: Dimensions { cols: 15, rows: 15 }, // Default Observer dimensions
        crossword_type: metadata.crossword_type,
        pdf: metadata.pdf,
    })
}

fn extract_observer_metadata(document: &Html, id: &str) -> Result<ObserverMetadata, AppError> {
    // Try to extract metadata from various possible locations
    let mut title = String::new();
    
    // Try footer title first
    let footer_selector = scraper::Selector::parse(".footer-title")?;
    if let Some(footer_element) = document.select(&footer_selector).next() {
        if let Some(text) = footer_element.text().next() {
            title = text.to_string();
        }
    }
    
    // If no footer title, try page title
    if title.is_empty() {
        let title_selector = scraper::Selector::parse("title")?;
        if let Some(title_element) = document.select(&title_selector).next() {
            if let Some(text) = title_element.text().next() {
                title = text.to_string();
            }
        }
    }
    
    // If still no title, use a default
    if title.is_empty() {
        title = format!("Observer Crossword {}", id);
    }
    
    // Parse title like "Everyman 4,108 (13 July)" or use defaults
    let (name, number, date) = parse_observer_title(&title).unwrap_or((
        "Observer".to_string(),
        id.parse::<i64>().unwrap_or(0),
        chrono::Utc::now().timestamp(),
    ));
    
    Ok(ObserverMetadata {
        id: id.to_string(),
        number,
        name,
        creator: None,
        date,
        web_publication_date: date,
        solution_available: false,
        date_solution_available: 0,
        crossword_type: "everyman".to_string(),
        pdf: None,
    })
}

fn parse_observer_title(title: &str) -> Result<(String, i64, i64), AppError> {
    // Parse title like "Everyman 4,108 (13 July)"
    let parts: Vec<&str> = title.split_whitespace().collect();
    if parts.len() >= 2 {
        let name = parts[0].to_string();
        let number_str = parts[1].replace(",", "");
        let number = number_str.parse::<i64>()
            .map_err(|_| AppError::InternalServerError(format!("Could not parse number from: {}", number_str)))?;
        
        // For now, use current timestamp as date
        let date = chrono::Utc::now().timestamp();
        
        Ok((name, number, date))
    } else {
        Err(AppError::InternalServerError(format!("Could not parse title: {}", title)))
    }
}

#[derive(Debug)]
struct ObserverMetadata {
    id: String,
    number: i64,
    name: String,
    creator: Option<GuardianCreator>,
    date: i64,
    web_publication_date: i64,
    solution_available: bool,
    date_solution_available: i64,
    crossword_type: String,
    pdf: Option<String>,
}

fn construct_headers() -> HeaderMap {
    let mut headers = HeaderMap::new();
    headers.insert("Accept", HeaderValue::from_static("text/html,application/xhtml+xml,application/xml;q=0.9,image/avif,image/webp,image/apng,*/*;q=0.8,application/signed-exchange;v=b3;q=0.7"));
    headers.insert(
        "accept-language",
        HeaderValue::from_static("en-GB,en-US;q=0.9,en;q=0.8"),
    );
    headers.insert(
        "user-agent",
        HeaderValue::from_static("Mozilla/5.0 (Linux; Android 6.0; Nexus 5 Build/MRA58N) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/132.0.0.0 Mobile Safari/537.36"),
    );
    headers
}

async fn get_document(url: String) -> Result<Html, AppError> {
    let client = reqwest::Client::new();

    let response1 = client.get(url).headers(construct_headers()).send().await;
    match response1 {
        Ok(r) => {
            let response = r.text().await?;
            Ok(Html::parse_document(&response))
        }
        Err(e) => {
            println!("Error: {} - {:#?}", e, e.source());
            Err(AppError::InternalServerError(e.to_string()))
        }
    }
}

async fn get_recent_crossword_nos(series: &str, page: &i32) -> Result<Vec<i64>, AppError> {
    let url = get_series_url(series, page);
    println!("Getting recent crossword nos for {series} from url: {url}");
    let selector = scraper::Selector::parse("a")?;
    let document = get_document(url).await;
    match document {
        Ok(doc) => {
            let a = doc.select(&selector);
            println!("Found {} crossword links", a.clone().count());

            let crossword_nos: Vec<i64> = a
                .map(|s| s.value().attr("href"))
                .flatten()
                .map(|s| s.to_string())
                .filter(|url| {
                    if is_observer_series(series) {
                        let series_url = format!("/article/{}-no-", series);
                        println!("Checking if {url} contains {series_url}");
                        url.contains(series_url.as_str())
                    } else {
                        let relative_url = format!("/crosswords/{}", series);
                        url.starts_with(relative_url.as_str()) && !url.ends_with("#comments")
                    }
                })
                .map(|url| {
                    if is_observer_series(series) {
                        // Extract number from Observer URL format /puzzles/speedy/article/speedy-no-1553 -> 1553
                        let re = Regex::new(r"speedy-no-(\d+)").unwrap();
                        let number = re.captures(&url)
                            .and_then(|caps| caps.get(1))
                            .and_then(|m| m.as_str().parse::<i64>().ok());
                    
                        println!("Number: {:?}", number);
                        number.unwrap_or(0)
                    } else {
                        // Extract number from Guardian URL format
                        let relative_url = format!("/crosswords/{}", series);
                        let number = url.as_str()
                            .replace(relative_url.as_str(), "")
                            .replace("/", "");
                        println!("Number: {}", number);
                        number.parse::<i64>().unwrap_or(0)
                    }
                })
                .collect();

            Ok(crossword_nos)
        }
        Err(e) => {
            println!("Error: {}", e);
            Err(e)
        }
    }
}

pub async fn bulk_update_series(
    pool: web::Data<DbPool>,
    series: &str,
    from_id: &i64,
    to_id: &i64,
) -> Result<String, AppError> {
    let min_number = get_min_crossword_number(series);
    let actual_from_id = std::cmp::max(*from_id, min_number);
    let actual_to_id = std::cmp::max(*to_id, min_number);
    
    if actual_from_id != *from_id || actual_to_id != *to_id {
        println!("Adjusted range for {} series: {}..{} -> {}..{}", 
                 series, from_id, to_id, actual_from_id, actual_to_id);
    }
    
    let existing_crosswords_nos: Vec<i64> =
        get_crossword_nos_for_series(pool.clone(), series.to_string()).await?;

    for id in actual_from_id..actual_to_id {
        if existing_crosswords_nos.contains(&id) {
            println!("Crossword {} already exists", id);
            continue;
        }
        let result = scrape_crossword(series, id.to_string()).await;
        match result {
            Ok(unified_crossword) => {
                let crossword =
                    serde_json::to_value(unified_crossword.clone()).map(|json_value| Crossword {
                        id: Uuid::new_v4().to_string(),
                        series: series.to_string(),
                        series_no: unified_crossword.number,
                        crossword_json: json_value,
                        date: unified_crossword.date,
                    });

                match crossword {
                    Ok(crossword) => {
                        store_crosswords(pool.clone(), vec![crossword]).await?;
                        println!("Successfully stored {series} crossword {id}",);
                    }
                    Err(e) => {
                        println!("Error storing {series} crossword {id}: {}", e);
                    }
                }
            }
            Err(e) => {
                println!("Error scraping {series} crossword {id}: {}", e);
            }
        }
    }
    Ok("Successfully scraped new crosswords".to_string())
}

pub async fn update_crosswords(
    pool: web::Data<DbPool>,
    series: &str,
    page: &i32,
) -> Result<String, AppError> {
    let new_crossword_nos: Vec<i64> = get_recent_crossword_nos(series, page).await?;
    println!("Found {} new crosswords", new_crossword_nos.len());
    let existing_crosswords_nos: Vec<i64> =
        get_crossword_nos_for_series(pool.clone(), series.to_string()).await?;

    let new_crosswords: Result<Vec<Crossword>, serde_json::Error> = future::try_join_all(
        new_crossword_nos
            .iter()
            .filter(|crossword_id| !existing_crosswords_nos.contains(crossword_id))
            .map(|crossword_id| scrape_crossword(series, crossword_id.to_string())),
    )
    .await?
    .iter()
    .map(|unified_crossword| {
        serde_json::to_value(unified_crossword).map(|json_value| Crossword {
            id: Uuid::new_v4().to_string(),
            series: series.to_string(),
            series_no: unified_crossword.number,
            crossword_json: json_value,
            date: unified_crossword.date,
        })
    })
    .collect();

    let updated_crosswords = store_crosswords(pool.clone(), new_crosswords?).await?;
    Ok(format!(
        "Successfully scraped {} new crosswords",
        updated_crosswords.to_string()
    ))
}

pub fn unified_to_crossword_dto(unified_crossword: UnifiedCrossword) -> CrosswordDto {
    let (across, down): (Vec<GuardianEntry>, Vec<GuardianEntry>) = unified_crossword
        .clone()
        .entries
        .into_iter()
        .partition(|n| n.direction == GuardianDirection::Across);
    fn to_clues(entries: Vec<GuardianEntry>, direction: String) -> Vec<Clue> {
        entries
            .iter()
            .map(|entry| Clue {
                number: entry.number,
                text: entry.clone().clue,
                direction: direction.clone(),
                length: vec![entry.length],
                solution: entry.solution.clone(),
            })
            .collect()
    }
    let index_to_clue_items_and_letter: HashMap<i64, Vec<InterimClue>> = unified_crossword
        .clone()
        .entries
        .iter()
        .flat_map(|x| to_interim_clue(x.clone(), unified_crossword.dimensions.cols))
        .into_group_map();

    let grid = (0..(unified_crossword.dimensions.cols * unified_crossword.dimensions.rows))
        .map(|x| get_cell(index_to_clue_items_and_letter.get(&x)))
        .collect();

    let mut clues = to_clues(down, "down".to_string());
    let across_clues = to_clues(across, "across".to_string());
    clues.append(&mut across_clues.clone());
    CrosswordDto {
        number_of_columns: unified_crossword.dimensions.cols,
        number_of_rows: unified_crossword.dimensions.rows,
        cells: grid,
        clues,
        series: unified_crossword.crossword_type,
        series_no: unified_crossword.number.to_string(),
        date: to_human_readable_date(unified_crossword.date),
        setter: unified_crossword
            .creator
            .map_or("".to_string(), |c| c.name),
    }
}

// Keep the old function for backward compatibility
pub fn guardian_to_crossword_dto(guardian_crossword: GuardianCrossword) -> CrosswordDto {
    unified_to_crossword_dto(guardian_crossword.into())
}

fn to_interim_clue(entry: GuardianEntry, columns: i64) -> Vec<(i64, InterimClue)> {
    print!("Entry: {:#?}", entry);
    let solution = entry.solution.clone();
    let clue_id = ClueId {
        number: entry.number,
        direction: guardian_to_dto_direction(entry.clone().direction),
        solution: entry.solution,
    };
    let initial_index = entry.position.x + entry.position.y * columns;
    let increment = match clue_id.direction {
        Direction::Across => 1,
        Direction::Down => columns,
    };

    let interim_clue = (
        clue_id.clone(),
        Some(entry.number),
        match solution.clone() {
            Some(s) => s.chars().next().unwrap().to_string(),
            None => "".to_string(),
        },
    );
    let first_position = (initial_index, interim_clue);
    let mut other_positions: Vec<(i64, InterimClue)> = (1..entry.length)
        .map(|i| {
            let other_index = initial_index + i * increment;
            let interim_clue = (
                clue_id.clone(),
                None,
                match solution.clone() {
                    Some(s) => s.chars().nth(i as usize).unwrap().to_string(),
                    None => "".to_string(),
                },
            );
            (other_index, interim_clue)
        })
        .collect();
    other_positions.push(first_position);
    other_positions
}
fn guardian_to_dto_direction(direction: GuardianDirection) -> Direction {
    match direction {
        GuardianDirection::Across => Direction::Across,
        GuardianDirection::Down => Direction::Down,
    }
}

fn get_cell(clue_items: Option<&Vec<InterimClue>>) -> Cell {
    match clue_items.clone() {
        None => Black,
        Some(clues) => {
            let first_clue = clues.get(0);
            let second_clue = clues.get(1);
            let number = first_clue
                .and_then(|(_, n, _s)| n.clone())
                .or_else(|| second_clue.and_then(|(_, n, _s)| n.clone()));
            first_clue
                .map(|(_, _, s)| White {
                    number,
                    letter: s.to_string(),
                })
                .unwrap_or(Black)
        }
    }
}
