// Optional desktop loader hooks. The host owns this immutable table for the life of
// the process. Each request owns its opaque hop until a redirect, completion, or
// transfer to the body worker. Returned strings and buffers use free().
#ifndef BAY_FILTER_NN_FILTER_HOOKS_H_
#define BAY_FILTER_NN_FILTER_HOOKS_H_

#include <stddef.h>
#include <stdint.h>

struct BayFilterRequest;
struct NNFilterHooks {
  const BayFilterRequest* (*prepare)(const char* url, const char* source, const char* type,
                                     const char* method, int64_t navigation_id);
  void (*release)(const BayFilterRequest*);
  // A null top requests security lists only (a temporary tab pause).
  // An unknown top in ordinary filtering is the empty string.
  bool (*match)(const BayFilterRequest*, const char* url, const char* top, const char* type,
                char** redirect, bool* any_origin);
  char* (*names)(const BayFilterRequest*, const char* top);
  bool (*blocked)(const BayFilterRequest*, const char* top, const char* headers);
  bool (*cname)(const BayFilterRequest*, const char* top, const char* alias);
  char* (*csp)(const BayFilterRequest*, const char* top);
  // Ask for header JSON synchronously, at most once, only for a matching header rule.
  char* (*response)(const BayFilterRequest*, const char* top, const char* ip, void* context,
                    const char* (*headers)(void*));
  bool (*discards_cookies)(const char* url, const char* top);
  bool (*wants_body)(const BayFilterRequest*, const char* top, int status, const char* content_type,
                     const char* disposition);
  uint8_t* (*body)(const BayFilterRequest*, const char* top, const char* content_type,
                   const uint8_t* body, size_t length, size_t* out_length);
};

#endif  // BAY_FILTER_NN_FILTER_HOOKS_H_
