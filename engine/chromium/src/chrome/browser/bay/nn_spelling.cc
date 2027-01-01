// Copyright 2026 Bay. Apache-2.0.

#include "chrome/browser/bay/nn_spelling.h"

#include <string>

#include "base/strings/string_util.h"
#include "chrome/browser/spellchecker/spellcheck_custom_dictionary.h"
#include "chrome/browser/spellchecker/spellcheck_factory.h"
#include "chrome/browser/spellchecker/spellcheck_service.h"
#include "components/spellcheck/common/spellcheck_common.h"

namespace {

SpellcheckCustomDictionary* DictionaryOf(Profile* profile) {
  SpellcheckService* service =
      profile ? SpellcheckServiceFactory::GetForContext(profile) : nullptr;
  return service ? service->GetCustomDictionary() : nullptr;
}

}  // namespace

NN_ENGINE_SERVICE(nn_spell_words, SpellWords) {
  SpellcheckCustomDictionary* dictionary = DictionaryOf(call.profile());
  if (!dictionary) {
    return call.TakeReply().Error(
        "Spell checking isn’t available in this profile");
  }
  const auto& words = dictionary->GetWords();
  bay::calls::SpellingWords answer;
  answer.words.assign(words.begin(), words.end());
  answer.loaded = dictionary->IsLoaded();
  call.TakeReply().Send(std::move(answer));
}

NN_ENGINE_SERVICE(nn_spell_word, SpellWord) {
  const std::string word(
      base::TrimWhitespaceASCII(call->word, base::TRIM_ALL));
  // The dictionary's own limits: one word, no spaces, short enough to keep.
  if (word.empty() ||
      word.size() > spellcheck::kMaxCustomDictionaryWordBytes ||
      !base::IsStringUTF8(word) ||
      word.find_first_of(" \t\r\n") != std::string::npos) {
    return call.TakeReply().Error("A word is one word of at most 99 bytes");
  }
  SpellcheckCustomDictionary* dictionary = DictionaryOf(call.profile());
  if (!dictionary || !dictionary->IsLoaded()) {
    return call.TakeReply().Error("The dictionary isn’t loaded yet");
  }
  const bool changed =
      call->add ? dictionary->AddWord(word) : dictionary->RemoveWord(word);
  call.TakeReply().Send({.changed = changed});
}
