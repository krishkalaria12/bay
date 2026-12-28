import BayCore

/// What was found for the words in the field, kept until something it depends on changes. Finding it reads the whole
/// store, and the card is drawn again for each step of its own movement.
@MainActor
final class SearchFound {
  struct Rows {
    var items: [Suggestion] = []
    /// What the field fills in after the typed text.
    var completion = ""
  }

  struct Answer {
    let search: AddressSearch
    let rows: Rows
    let synced: [SyncedTabMatch]
  }

  struct Question: Equatable {
    let session: SearchSession
    let words: SearchWords
    /// Whether history is really to be cleared, which hides the rest.
    let asking: Bool
    let engine: [String]
    let site: [Suggestion]
    let page: String?
    /// Private tabs are found once Private is unlocked.
    let locked: Bool
    let space: String
    let sync: SyncView?
  }

  private var last: (question: Question, answer: Answer)?

  func answer(to question: Question, find: () -> Answer) -> Answer {
    if let last, last.question == question { return last.answer }
    let answer = find()
    last = (question, answer)
    return answer
  }
}
