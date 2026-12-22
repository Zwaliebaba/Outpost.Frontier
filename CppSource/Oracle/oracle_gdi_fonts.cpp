// Oracle.exe gdi-fonts <fixture directory> <output directory> (work package P4.12): GDI's text
// metrics on this machine, for crates/neuron-client/tests/gdi_font_metrics.rs, which compares
// them with the DirectWrite backend's (neuron-client::platform::dwrite) and runs the font
// autoscale search over both.
//
// Each line of tests/fixtures/oracle/gdi_fonts.list is "face|lfHeight|lfWeight|lfItalic". The
// face is realised with the LOGFONTA that FontImp::Init and BuildRichTextLogFont build
// (font_imp.cpp, common_textrender.cpp: DEFAULT_CHARSET, OUT_TT_PRECIS, ANTIALIASED_QUALITY,
// the name cut to 31 bytes) on a memory DC, and one line of gdi_fonts.jsonl records the face GDI
// chose (GetTextFaceA), its TEXTMETRICA (height, ascent, descent, internal and external leading,
// average and maximum character width), GetCharWidthW of U+0020..U+007E and
// GetTextExtentPointW of FontImp's calibration pangram. Every value is a decimal string.
//
// A second output, gdi_glyphs.jsonl, records the glyphs themselves for tests/gdi_glyphs.rs. Each
// line of tests/fixtures/oracle/gdi_glyphs.list is "face|lfHeight|lfWeight|lfItalic|RRGGBB|text";
// the string is drawn as font_atlas.cpp draws it (FontAtlasEnsureScratch's screen-compatible
// 256 x 256 bitmap, TA_LEFT | TA_TOP, TRANSPARENT over black, ExtTextOutW with ETO_OPAQUE, then
// GetDIBits into 16-bit BI_RGB), in the colour given. "red" holds the five-bit values of the red
// channel, a row per word and a digit of 0-9a-v per pixel; "green" and "blue" follow where a pixel's
// channels are not all the same. "levels8" counts the 8-bit red values before the cut to five bits.
// The file's first line has the machine's font smoothing settings and the screen's depth, on which
// all of this depends.
//
// The output depends on the fonts installed on the machine that runs it, so this is a mode of
// its own and not one of the neuron-client suites; CI's oracle job runs it on its runner.

#include <windows.h>

#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <wchar.h>

#include <string>
#include <vector>

#include "oracle_support.h"

using namespace oracle;

namespace
{
    // font_imp.cpp kPangram.
    const wchar_t kPangram[] = L"In the beginning the Earth was without form and void.";

    std::vector<std::string> SplitFields(const std::string& Line)
    {
        std::vector<std::string> Fields;
        std::string Current;
        for (size_t Index = 0; Index < Line.size(); ++Index)
        {
            if (Line[Index] == '|')
            {
                Fields.push_back(Current);
                Current.clear();
            }
            else
            {
                Current += Line[Index];
            }
        }
        Fields.push_back(Current);
        return Fields;
    }

    // A face name as a JSON string body: printable ASCII kept, '"' and '\\' escaped, anything
    // else as \u00XX.
    std::string JsonText(const char* Text)
    {
        std::string Out;
        for (const unsigned char* Cursor = reinterpret_cast<const unsigned char*>(Text); *Cursor;
             ++Cursor)
        {
            const unsigned char Ch = *Cursor;
            if (Ch == '"' || Ch == '\\')
            {
                Out += '\\';
                Out += static_cast<char>(Ch);
            }
            else if (Ch >= 0x20 && Ch < 0x7f)
            {
                Out += static_cast<char>(Ch);
            }
            else
            {
                Out += Format("\\u%04x", static_cast<unsigned>(Ch));
            }
        }
        return Out;
    }

    // Same size and layout as font_atlas.cpp's scratch bitmap.
    const int kScratch = 256;

    LOGFONTA FontRecord(const std::string& Face, int Height, int Weight, int Italic)
    {
        LOGFONTA LogFont;
        memset(&LogFont, 0, sizeof(LogFont));
        LogFont.lfHeight = Height;
        LogFont.lfWeight = Weight;
        LogFont.lfItalic = Italic != 0 ? 1 : 0;
        LogFont.lfCharSet = 1;      // DEFAULT_CHARSET
        LogFont.lfOutPrecision = 4; // OUT_TT_PRECIS
        LogFont.lfClipPrecision = 0;
        LogFont.lfQuality = 4;      // ANTIALIASED_QUALITY
        LogFont.lfPitchAndFamily = 0;
        strncpy(LogFont.lfFaceName, Face.c_str(), 0x1f);
        LogFont.lfFaceName[0x1f] = '\0';
        return LogFont;
    }

    void GdiFontsSuite()
    {
        Suite Out("gdi_fonts.jsonl");
        const std::vector<std::string> Lines = InputLines("gdi_fonts.list");
        HDC Dc = CreateCompatibleDC(nullptr);
        if (Dc == nullptr)
        {
            fprintf(stderr, "CreateCompatibleDC failed\n");
            GFailed = true;
            return;
        }
        for (size_t Case = 0; Case < Lines.size(); ++Case)
        {
            const std::vector<std::string> Fields = SplitFields(Lines[Case]);
            if (Fields.size() != 4)
            {
                fprintf(stderr, "gdi_fonts.list: bad line %u\n", static_cast<unsigned>(Case));
                GFailed = true;
                continue;
            }
            const std::string Head = Format(
                "{\"case\":\"%u\",\"face\":\"%s\",\"height\":\"%d\",\"weight\":\"%d\",\"italic\":\"%d\"",
                static_cast<unsigned>(Case), JsonText(Fields[0].c_str()).c_str(),
                atoi(Fields[1].c_str()), atoi(Fields[2].c_str()), atoi(Fields[3].c_str()) != 0 ? 1 : 0);

            const LOGFONTA LogFont = FontRecord(Fields[0], atoi(Fields[1].c_str()),
                                                atoi(Fields[2].c_str()), atoi(Fields[3].c_str()));

            HFONT Font = CreateFontIndirectA(&LogFont);
            if (Font == nullptr)
            {
                Out.Line(Head + ",\"error\":\"CreateFontIndirectA\"}");
                continue;
            }
            HGDIOBJ const Previous = SelectObject(Dc, Font);

            char Face[LF_FACESIZE + 1];
            memset(Face, 0, sizeof(Face));
            GetTextFaceA(Dc, LF_FACESIZE, Face);

            TEXTMETRICA Metrics;
            memset(&Metrics, 0, sizeof(Metrics));
            GetTextMetricsA(Dc, &Metrics);

            std::string Widths;
            for (UINT Ch = 0x20; Ch < 0x7f; ++Ch)
            {
                INT Width = 0;
                GetCharWidthW(Dc, Ch, Ch, &Width);
                if (Ch != 0x20)
                    Widths += ' ';
                Widths += Format("%d", Width);
            }

            SIZE Extent;
            Extent.cx = 0;
            Extent.cy = 0;
            GetTextExtentPointW(Dc, kPangram, static_cast<int>(wcslen(kPangram)), &Extent);

            Out.Line(Head +
                     Format(",\"text_face\":\"%s\",\"tm\":\"%d %d %d %d %d %d %d\",\"widths\":\"%s\","
                            "\"pangram\":\"%d %d\"}",
                            JsonText(Face).c_str(), static_cast<int>(Metrics.tmHeight),
                            static_cast<int>(Metrics.tmAscent), static_cast<int>(Metrics.tmDescent),
                            static_cast<int>(Metrics.tmInternalLeading),
                            static_cast<int>(Metrics.tmExternalLeading),
                            static_cast<int>(Metrics.tmAveCharWidth),
                            static_cast<int>(Metrics.tmMaxCharWidth), Widths.c_str(),
                            static_cast<int>(Extent.cx), static_cast<int>(Extent.cy)));

            SelectObject(Dc, Previous);
            DeleteObject(Font);
        }
        DeleteDC(Dc);
    }

    unsigned SmoothingSetting(UINT Action)
    {
        UINT Value = 0;
        if (SystemParametersInfoW(Action, 0, &Value, 0) == FALSE)
            return 0xffffffffu;
        return Value;
    }

    // The bitmap's rows as BI_RGB of Bits bits a pixel, top row first. The bitmap must not be
    // selected into Dc.
    bool ReadBitmap(HDC Dc, HBITMAP Bitmap, WORD Bits, void* Pixels)
    {
        BITMAPINFO Info;
        memset(&Info, 0, sizeof(Info));
        Info.bmiHeader.biSize = sizeof(BITMAPINFOHEADER);
        Info.bmiHeader.biWidth = kScratch;
        Info.bmiHeader.biHeight = -kScratch;
        Info.bmiHeader.biPlanes = 1;
        Info.bmiHeader.biBitCount = Bits;
        Info.bmiHeader.biCompression = BI_RGB;
        return GetDIBits(Dc, Bitmap, 0, kScratch, Pixels, &Info, DIB_RGB_COLORS) == kScratch;
    }

    // One channel of the top left Width x Height pixels, five bits from Shift on.
    std::string ChannelRows(const std::vector<unsigned short>& Pixels, int Width, int Height, int Shift)
    {
        std::string Out;
        for (int Y = 0; Y < Height; ++Y)
        {
            if (Y != 0)
                Out += ' ';
            for (int X = 0; X < Width; ++X)
                Out += "0123456789abcdefghijklmnopqrstuv"[(Pixels[Y * kScratch + X] >> Shift) & 0x1f];
        }
        return Out;
    }

    void GdiGlyphsSuite()
    {
        Suite Out("gdi_glyphs.jsonl");
        const std::vector<std::string> Lines = InputLines("gdi_glyphs.list");
        HDC const Screen = GetDC(nullptr);
        HDC const Dc = CreateCompatibleDC(Screen);
        HBITMAP const Bitmap = CreateCompatibleBitmap(Screen, kScratch, kScratch);
        if (Dc == nullptr || Bitmap == nullptr)
        {
            fprintf(stderr, "the glyph bitmap cannot be made\n");
            GFailed = true;
            return;
        }
        // SPI_GETFONTSMOOTHING, SPI_GETFONTSMOOTHINGTYPE (1 standard, 2 ClearType),
        // SPI_GETFONTSMOOTHINGCONTRAST and SPI_GETFONTSMOOTHINGORIENTATION; 4294967295 where the
        // call fails.
        Out.Line(Format("{\"smoothing\":\"%u\",\"type\":\"%u\",\"contrast\":\"%u\","
                        "\"orientation\":\"%u\",\"bits\":\"%d\",\"dpi\":\"%d\"}",
                        SmoothingSetting(0x004A), SmoothingSetting(0x200A), SmoothingSetting(0x200C),
                        SmoothingSetting(0x2012), GetDeviceCaps(Screen, BITSPIXEL),
                        GetDeviceCaps(Screen, LOGPIXELSY)));
        ReleaseDC(nullptr, Screen);
        HGDIOBJ const PreviousBitmap = SelectObject(Dc, Bitmap);
        SetTextAlign(Dc, TA_LEFT | TA_TOP);
        SetBkColor(Dc, RGB(0, 0, 0));
        SetBkMode(Dc, TRANSPARENT);
        std::vector<unsigned short> Pixels(kScratch * kScratch);
        std::vector<unsigned int> Wide(kScratch * kScratch);
        for (size_t Case = 0; Case < Lines.size(); ++Case)
        {
            const std::vector<std::string> Fields = SplitFields(Lines[Case]);
            if (Fields.size() != 6 || Fields[4].size() != 6)
            {
                fprintf(stderr, "gdi_glyphs.list: bad line %u\n", static_cast<unsigned>(Case));
                GFailed = true;
                continue;
            }
            const LOGFONTA LogFont = FontRecord(Fields[0], atoi(Fields[1].c_str()),
                                                atoi(Fields[2].c_str()), atoi(Fields[3].c_str()));
            const unsigned long Colour = strtoul(Fields[4].c_str(), nullptr, 16);
            const std::wstring Text(Fields[5].begin(), Fields[5].end());

            HFONT const Font = CreateFontIndirectA(&LogFont);
            if (Font == nullptr)
            {
                fprintf(stderr, "gdi_glyphs.list: no font for line %u\n", static_cast<unsigned>(Case));
                GFailed = true;
                continue;
            }
            HGDIOBJ const PreviousFont = SelectObject(Dc, Font);
            char Face[LF_FACESIZE + 1];
            memset(Face, 0, sizeof(Face));
            GetTextFaceA(Dc, LF_FACESIZE, Face);
            TEXTMETRICA Metrics;
            memset(&Metrics, 0, sizeof(Metrics));
            GetTextMetricsA(Dc, &Metrics);
            SIZE Extent;
            Extent.cx = 0;
            Extent.cy = 0;
            GetTextExtentPointW(Dc, Text.c_str(), static_cast<int>(Text.size()), &Extent);
            const int Width = Extent.cx < kScratch ? static_cast<int>(Extent.cx) : kScratch;
            const int Height = Metrics.tmHeight < kScratch ? static_cast<int>(Metrics.tmHeight) : kScratch;

            SetTextColor(Dc, RGB((Colour >> 16) & 0xff, (Colour >> 8) & 0xff, Colour & 0xff));
            RECT Clip;
            Clip.left = 0;
            Clip.top = 0;
            Clip.right = Width;
            Clip.bottom = Height;
            const BOOL Drawn = ExtTextOutW(Dc, 0, 0, ETO_OPAQUE, &Clip, Text.c_str(),
                                           static_cast<UINT>(Text.size()), nullptr);
            GdiFlush();
            SelectObject(Dc, PreviousBitmap);
            const bool bRead = ReadBitmap(Dc, Bitmap, 16, Pixels.data()) &&
                               ReadBitmap(Dc, Bitmap, 32, Wide.data());
            SelectObject(Dc, Bitmap);
            SelectObject(Dc, PreviousFont);
            DeleteObject(Font);
            if (Drawn == FALSE || !bRead)
            {
                fprintf(stderr, "gdi_glyphs.list: line %u was not drawn\n", static_cast<unsigned>(Case));
                GFailed = true;
                continue;
            }

            unsigned Counts[256];
            memset(Counts, 0, sizeof(Counts));
            bool bGrey = true;
            for (int Y = 0; Y < Height; ++Y)
            {
                for (int X = 0; X < Width; ++X)
                {
                    const unsigned short Pixel = Pixels[Y * kScratch + X];
                    const int Red = (Pixel >> 10) & 0x1f;
                    bGrey = bGrey && Red == ((Pixel >> 5) & 0x1f) && Red == (Pixel & 0x1f);
                    ++Counts[(Wide[Y * kScratch + X] >> 16) & 0xff];
                }
            }
            std::string Levels;
            for (int Level = 0; Level < 256; ++Level)
            {
                if (Counts[Level] == 0)
                    continue;
                if (!Levels.empty())
                    Levels += ' ';
                Levels += Format("%d:%u", Level, Counts[Level]);
            }
            std::string Record = Format(
                "{\"case\":\"%u\",\"face\":\"%s\",\"height\":\"%d\",\"weight\":\"%d\",\"italic\":\"%d\","
                "\"colour\":\"%06lx\",\"text\":\"%s\",\"text_face\":\"%s\",\"extent\":\"%d %d\","
                "\"size\":\"%d %d\",\"levels8\":\"",
                static_cast<unsigned>(Case), JsonText(Fields[0].c_str()).c_str(),
                static_cast<int>(LogFont.lfHeight), static_cast<int>(LogFont.lfWeight),
                LogFont.lfItalic != 0 ? 1 : 0, Colour, JsonText(Fields[5].c_str()).c_str(),
                JsonText(Face).c_str(), static_cast<int>(Extent.cx), static_cast<int>(Extent.cy),
                Width, Height);
            Record += Levels;
            Record += "\",\"red\":\"" + ChannelRows(Pixels, Width, Height, 10);
            if (!bGrey)
            {
                Record += "\",\"green\":\"" + ChannelRows(Pixels, Width, Height, 5);
                Record += "\",\"blue\":\"" + ChannelRows(Pixels, Width, Height, 0);
            }
            Out.Line(Record + "\"}");
        }
        SelectObject(Dc, PreviousBitmap);
        DeleteObject(Bitmap);
        DeleteDC(Dc);
    }
}

int RunGdiFontsMode(int Argc, char** Argv)
{
    if (Argc != 4)
    {
        fprintf(stderr, "usage: Oracle.exe gdi-fonts <fixture directory> <output directory>\n");
        return 2;
    }
    GFixtureDir = Argv[2];
    GOutputDir = Argv[3];
    if (!SetCurrentDirectoryA(GFixtureDir.c_str()))
    {
        fprintf(stderr, "cannot enter %s\n", GFixtureDir.c_str());
        return 2;
    }
    GdiFontsSuite();
    GdiGlyphsSuite();
    return GFailed ? 1 : 0;
}
