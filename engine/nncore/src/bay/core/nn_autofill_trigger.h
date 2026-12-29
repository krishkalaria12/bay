// Track the focused field per tab and ask its renderer for autofill suggestions on demand.

#ifndef BAY_CORE_NN_AUTOFILL_TRIGGER_H_
#define BAY_CORE_NN_AUTOFILL_TRIGGER_H_

namespace content {
class WebContents;
}

namespace nncore {

void TrackAutofillFocus(content::WebContents* contents);
// passwords: the saved-passwords list (Chrome's manual fallback); else the field's own.
bool ShowAutofillSuggestions(content::WebContents* contents, bool passwords);

}  // namespace nncore

#endif  // BAY_CORE_NN_AUTOFILL_TRIGGER_H_
