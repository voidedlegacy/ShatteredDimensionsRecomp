#pragma once
/* json_edit.h -- reads and replaces single values of a JSON object and leaves
 * every other byte alone. For settings.json and controls.json on Linux and
 * Windows. Comments are skipped. Values are passed on as they are written:
 * `quote` and `unquote` are for texts. */
#include <algorithm>
#include <cstddef>
#include <cstdint>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <string>

namespace json_edit {

inline size_t skip_space(const std::string& t, size_t i)
{
    for (;;) {
        while (i < t.size() && std::strchr(" \t\r\n", t[i]) && t[i]) i++;
        if (t.compare(i, 2, "//") == 0) i = std::min(t.find('\n', i), t.size());
        else if (t.compare(i, 2, "/*") == 0) {
            const size_t end = t.find("*/", i + 2);
            i = end == std::string::npos ? t.size() : end + 2;
        } else return i;
    }
}
inline size_t skip_string(const std::string& t, size_t i)      /* at the first quote */
{
    for (i++; i < t.size() && t[i] != '"'; i++) if (t[i] == '\\') i++;
    return std::min(i + 1, t.size());
}
inline size_t skip_value(const std::string& t, size_t i)
{
    int depth = 0;
    while (i < t.size()) {
        const char c = t[i];
        if (c == '"') { i = skip_string(t, i); if (!depth) return i; continue; }
        if (depth && c == '/') { const size_t n = skip_space(t, i); i = n > i ? n : i + 1; continue; }
        if (c == '{' || c == '[') depth++;
        else if (c == '}' || c == ']') { if (!depth) return i; if (!--depth) return i + 1; }
        else if (!depth && std::strchr(", \t\r\n/", c)) return i;
        i++;
    }
    return i;
}

struct Span { size_t begin = 0, end = 0; };
enum class Found { Yes, No, Broken };

/* `inside` is where the object's first entry is or would be. */
inline Found find(const std::string& t, const char* key, Span& value, size_t& inside, bool& empty)
{
    size_t i = skip_space(t, t.compare(0, 3, "\xEF\xBB\xBF") == 0 ? 3 : 0);
    if (i >= t.size() || t[i] != '{') return Found::Broken;
    inside = ++i;
    empty = true;
    Found result = Found::No;
    for (;;) {
        i = skip_space(t, i);
        if (i >= t.size()) return Found::Broken;
        if (t[i] == '}') return result;
        if (t[i] != '"') return Found::Broken;
        empty = false;
        const size_t name = i + 1;
        i = skip_string(t, i);
        const bool match = t.compare(name, i - 1 - name, key) == 0;
        i = skip_space(t, i);
        if (i >= t.size() || t[i] != ':') return Found::Broken;
        i = skip_space(t, i + 1);
        const size_t end = skip_value(t, i);
        if (end == i) return Found::Broken;
        if (match) { value = {i, end}; result = Found::Yes; }
        i = skip_space(t, end);
        if (i < t.size() && t[i] == ',') i++;
        else if (i >= t.size() || t[i] != '}') return Found::Broken;
    }
}

inline bool get(const std::string& t, const char* key, std::string& raw)
{
    Span v; size_t inside; bool empty;
    if (find(t, key, v, inside, empty) != Found::Yes) return false;
    raw = t.substr(v.begin, v.end - v.begin);
    return true;
}

inline bool set(std::string& t, const char* key, const std::string& raw)
{
    Span v; size_t inside = 0; bool empty = true;
    switch (find(t, key, v, inside, empty)) {
    case Found::Broken: return false;
    case Found::Yes:    t.replace(v.begin, v.end - v.begin, raw); return true;
    case Found::No:     break;
    }
    t.insert(inside, std::string("\n  \"") + key + "\": " + raw + (empty ? "\n" : ","));
    return true;
}

inline std::string quote(const std::string& text)
{
    std::string out = "\"";
    for (const char c : text) {
        if (c == '"' || c == '\\') { out += '\\'; out += c; }
        else if (static_cast<unsigned char>(c) < 0x20) {
            char code[8];
            std::snprintf(code, sizeof code, "\\u%04x", static_cast<unsigned>(c));
            out += code;
        } else out += c;
    }
    return out + '"';
}

inline void put_utf8(std::string& out, uint32_t c)
{
    if (c < 0x80) { out += static_cast<char>(c); return; }
    const int more = c < 0x800 ? 1 : c < 0x10000 ? 2 : 3;
    static const unsigned char lead[] = {0, 0xC0, 0xE0, 0xF0};
    out += static_cast<char>(lead[more] | (c >> (6 * more)));
    for (int k = more - 1; k >= 0; k--) out += static_cast<char>(0x80 | ((c >> (6 * k)) & 0x3F));
}

/* "" for anything that is not a text. */
inline std::string unquote(const std::string& raw)
{
    if (raw.size() < 2 || raw.front() != '"' || raw.back() != '"') return {};
    const size_t end = raw.size() - 1;
    const auto hex = [&](size_t at) -> uint32_t {
        return at + 4 <= end ? static_cast<uint32_t>(std::strtoul(raw.substr(at, 4).c_str(), nullptr, 16)) : 0xFFFD;
    };
    std::string out;
    for (size_t i = 1; i < end; i++) {
        if (raw[i] != '\\' || i + 1 >= end) { out += raw[i]; continue; }
        switch (raw[++i]) {
        case 'n': out += '\n'; break;
        case 't': out += '\t'; break;
        case 'r': out += '\r'; break;
        case 'b': out += '\b'; break;
        case 'f': out += '\f'; break;
        case 'u': {
            uint32_t c = hex(i + 1);
            i += 4;
            if (c >= 0xD800 && c < 0xDC00 && raw.compare(i + 1, 2, "\\u") == 0) {
                const uint32_t low = hex(i + 3);
                if (low >= 0xDC00 && low < 0xE000) { c = 0x10000 + ((c - 0xD800) << 10) + (low - 0xDC00); i += 6; }
            }
            put_utf8(out, c >= 0xD800 && c < 0xE000 ? 0xFFFD : c);
            break;
        }
        default: out += raw[i];
        }
    }
    return out;
}

}  // namespace json_edit
