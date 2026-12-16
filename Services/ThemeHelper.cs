using System.Windows;
using System.Windows.Media;
using GlassDock.Models;
using Microsoft.Win32;

namespace GlassDock.Services;

public sealed record GlassPalette(
    bool IsDark,
    Color AccentColor,
    Brush SurfaceBrush,
    Brush TopSheenBrush,
    Brush BorderBrush,
    Brush GlowBorderBrush,
    Brush PrimaryTextBrush,
    Brush SecondaryTextBrush,
    Brush SeparatorBrush,
    Brush IndicatorBrush,
    Brush TooltipBackgroundBrush,
    Brush TooltipForegroundBrush,
    Color ShadowColor);

public static class ThemeHelper
{
    public static bool ResolveIsDarkTheme(string? setting)
    {
        if (string.Equals(setting, "Light", StringComparison.OrdinalIgnoreCase))
            return false;

        if (string.Equals(setting, "Auto", StringComparison.OrdinalIgnoreCase))
        {
            try
            {
                using var key = Registry.CurrentUser.OpenSubKey(
                    @"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize", false);
                object? val = key?.GetValue("AppsUseLightTheme");
                if (val is int lightVal)
                    return lightVal == 0;
            }
            catch
            {
                // Default to dark if registry unavailable
            }
        }

        return true;
    }

    public static Color ParseAccentColor(string? hex)
    {
        if (!string.IsNullOrWhiteSpace(hex))
        {
            try
            {
                if (ColorConverter.ConvertFromString(hex) is Color c)
                    return c;
            }
            catch
            {
                // Fallback below
            }
        }
        return Color.FromRgb(96, 165, 250); // #60A5FA Ocean Blue
    }

    public static GlassPalette BuildPalette(AppSettings s, bool isIsland = false)
    {
        bool isDark = ResolveIsDarkTheme(s.GlassTheme);
        Color accent = ParseAccentColor(s.AccentTintHex);

        double baseOpacity = isIsland ? Math.Clamp(s.GlassOpacity + 0.16, 0.55, 0.96) : s.GlassOpacity;
        byte alpha = (byte)Math.Clamp((int)Math.Round(baseOpacity * 255), 55, 248);
        byte glowAlpha = (byte)Math.Clamp((int)Math.Round(s.BorderGlowIntensity * 145), 0, 175);

        // The Dynamic Island is a black hardware-like capsule regardless of the
        // dashboard's light/dark preference. Keep the glass rim and accent glow,
        // but preserve the high contrast that makes the Island read as a notch.
        if (isIsland)
        {
            byte islandAlpha = (byte)Math.Max((int)alpha, 244);
            var islandSurface = new LinearGradientBrush(
                Color.FromArgb(islandAlpha, 4, 5, 8),
                Color.FromArgb((byte)Math.Min(255, islandAlpha + 8), 8, 10, 15),
                90);
            islandSurface.Freeze();

            var islandSheen = new LinearGradientBrush(
                Color.FromArgb(14, 255, 255, 255),
                Color.FromArgb(0, 255, 255, 255),
                90);
            islandSheen.Freeze();

            var islandBorder = new LinearGradientBrush(
                Color.FromArgb(72, 255, 255, 255),
                Color.FromArgb(18, 255, 255, 255),
                90);
            islandBorder.Freeze();

            var islandGlow = new SolidColorBrush(Color.FromArgb(glowAlpha, accent.R, accent.G, accent.B));
            islandGlow.Freeze();

            var islandSecondary = new SolidColorBrush(Color.FromArgb(196, 203, 213, 225));
            islandSecondary.Freeze();

            var islandSeparator = new SolidColorBrush(Color.FromArgb(54, 255, 255, 255));
            islandSeparator.Freeze();

            var islandTooltip = new SolidColorBrush(Color.FromArgb(242, 12, 15, 22));
            islandTooltip.Freeze();

            var islandIndicator = new SolidColorBrush(accent);
            islandIndicator.Freeze();

            return new GlassPalette(
                true, accent, islandSurface, islandSheen, islandBorder, islandGlow,
                Brushes.White, islandSecondary, islandSeparator, islandIndicator,
                islandTooltip, Brushes.White, Color.FromRgb(0, 0, 0));
        }

        if (isDark)
        {
            // Liquid Glass v2.2 frosted obsidian gradient (#1A243C -> #0B101D)
            byte r1 = (byte)Math.Clamp(22 + accent.R * 0.06, 0, 255);
            byte g1 = (byte)Math.Clamp(30 + accent.G * 0.06, 0, 255);
            byte b1 = (byte)Math.Clamp(48 + accent.B * 0.08, 0, 255);

            var surface = new LinearGradientBrush(
                Color.FromArgb(alpha, r1, g1, b1),
                Color.FromArgb((byte)Math.Min(255, alpha + 20), 11, 16, 29),
                90);
            surface.Freeze();

            var sheen = new LinearGradientBrush(
                Color.FromArgb(54, 255, 255, 255),
                Color.FromArgb(0, 255, 255, 255),
                90);
            sheen.Freeze();

            // Crisp 1px top-highlight glass rim
            var border = new LinearGradientBrush(
                Color.FromArgb(132, 255, 255, 255),
                Color.FromArgb(38, 255, 255, 255),
                90);
            border.Freeze();

            var glowBorder = new SolidColorBrush(Color.FromArgb(glowAlpha, accent.R, accent.G, accent.B));
            glowBorder.Freeze();

            var secText = new SolidColorBrush(Color.FromArgb(196, 203, 213, 225));
            secText.Freeze();

            var sep = new SolidColorBrush(Color.FromArgb(62, 255, 255, 255));
            sep.Freeze();

            var indicator = new SolidColorBrush(accent);
            indicator.Freeze();

            var tipBg = new SolidColorBrush(Color.FromArgb(242, 15, 23, 42));
            tipBg.Freeze();

            return new GlassPalette(
                true, accent, surface, sheen, border, glowBorder,
                Brushes.White, secText, sep, indicator, tipBg, Brushes.White,
                Color.FromRgb(0, 0, 0));
        }
        else
        {
            byte r1 = (byte)Math.Clamp(244 + accent.R * 0.03, 0, 255);
            byte g1 = (byte)Math.Clamp(247 + accent.G * 0.03, 0, 255);
            byte b1 = (byte)Math.Clamp(252 + accent.B * 0.03, 0, 255);

            var surface = new LinearGradientBrush(
                Color.FromArgb(alpha, r1, g1, b1),
                Color.FromArgb((byte)Math.Min(255, alpha + 14), 224, 231, 244),
                90);
            surface.Freeze();

            var sheen = new LinearGradientBrush(
                Color.FromArgb(120, 255, 255, 255),
                Color.FromArgb(0, 255, 255, 255),
                90);
            sheen.Freeze();

            var border = new LinearGradientBrush(
                Color.FromArgb(215, 255, 255, 255),
                Color.FromArgb(80, 148, 163, 184),
                90);
            border.Freeze();

            var glowBorder = new SolidColorBrush(Color.FromArgb(glowAlpha, accent.R, accent.G, accent.B));
            glowBorder.Freeze();

            var priText = new SolidColorBrush(Color.FromRgb(15, 23, 42));
            priText.Freeze();

            var secText = new SolidColorBrush(Color.FromRgb(71, 85, 105));
            secText.Freeze();

            var sep = new SolidColorBrush(Color.FromArgb(72, 30, 41, 59));
            sep.Freeze();

            var indicator = new SolidColorBrush(accent);
            indicator.Freeze();

            var tipBg = new SolidColorBrush(Color.FromArgb(242, 250, 252, 255));
            tipBg.Freeze();

            return new GlassPalette(
                false, accent, surface, sheen, border, glowBorder,
                priText, secText, sep, indicator, tipBg, priText,
                Color.FromRgb(15, 23, 42));
        }
    }
}
