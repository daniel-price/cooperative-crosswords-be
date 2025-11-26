use scraper::Html;

use crate::{models::errors::AppError, services::crossword_service::UnifiedCrossword};


pub fn scrape_observer_crossword(document: &Html, id: &str) -> Result<UnifiedCrossword, AppError> {
    todo!("Not implemented");
}


#[cfg(test)]
mod tests {
    use std::fs;

    use crate::models::guardian::{Dimensions, GuardianDirection, GuardianEntry, Position, SeparatorLocations};

    use super::*;

    #[test]
    fn it_scrapes_everyman_crossword() {
      //read html from file
      let html = fs::read_to_string("./src/services/test_observer_crossword.html").unwrap();
      let document = Html::parse_document(&html);
        let result = scrape_observer_crossword(&document, "4115").unwrap();
        assert_eq!(result, 
            UnifiedCrossword {
                id: "4115".to_string(),
                number: 4115,
                name: "Everyman No. 4,115".to_string(),
                creator: None,
                date: 1725724800,
                web_publication_date: 1725724800,
                entries: vec![
                    GuardianEntry {
                        id: "1".to_string(),
                        number: 1,
                        human_number: "1".to_string(),
                        clue: "Camus lost in sad - on reflection - Arabian metropolis(8)".to_string(),
                        direction: GuardianDirection::Across,
                        length: 8,
                        group: vec!["1-across".to_string()],
                        position: Position { x: 0, y: 0 },
                        separator_locations: SeparatorLocations { field: vec![] },
                        solution: None,
                    },
                    GuardianEntry {
                        id: "5".to_string(),
                        number: 5,
                        human_number: "5".to_string(),
                        clue: "Where students learn waters of Oxbridge matter(6)".to_string(),
                        direction: GuardianDirection::Across,
                        length: 6,
                        group: vec!["5-across".to_string()],
                        position: Position { x: 9, y: 0 },
                        separator_locations: SeparatorLocations { field: vec![] },
                        solution: None,
                    },

                ],
                solution_available: false,
                date_solution_available: 0,
                dimensions: Dimensions { cols: 15, rows: 15 },
                crossword_type: "everyman".to_string(),
                pdf: None,
            }
        );
    }
}
