// Native macOS E2 Accessibility point probe (ADR-0006): full 6-attribute name
// extraction, <=2-hop parent walk with unconditional AXSecureTextField ancestor
// redaction, and mandatory window-bounds clipping.

#import <ApplicationServices/ApplicationServices.h>
#import <CoreGraphics/CoreGraphics.h>
#import <Foundation/Foundation.h>
#include <mach/mach_time.h>
#include <stdint.h>
#include <string.h>

#import "mac_capture_common.h"

typedef struct {
    int32_t ok;
    int32_t is_password;
    uint32_t pid;
    uint8_t depth;
    uint8_t has_rect;
    uint8_t has_parent_rect;
    uint8_t _pad;
    double elem_x, elem_y, elem_w, elem_h;
    double parent_x, parent_y, parent_w, parent_h;
    char name[256];
    char role[64];
    char role_name[64];
    char identifier[128];
    uint64_t query_us;
} LumenMacAxResult;

int lumen_mac_ax_is_trusted(void) {
    return AXIsProcessTrusted() ? 1 : 0;
}

void lumen_mac_ax_enable_manual_a11y(uint32_t pid) {
    if (pid == 0 || !AXIsProcessTrusted()) return;
    AXUIElementRef app = AXUIElementCreateApplication((pid_t)pid);
    if (!app) return;
    // Ignore -25205 (native apps); NEVER set AXEnhancedUserInterface (-25208).
    (void)AXUIElementSetAttributeValue(app, CFSTR("AXManualAccessibility"), kCFBooleanTrue);
    CFRelease(app);
}

static NSString *ax_copy_string(AXUIElementRef el, CFStringRef attr) {
    CFTypeRef val = NULL;
    if (AXUIElementCopyAttributeValue(el, attr, &val) != kAXErrorSuccess || !val) {
        return @"";
    }
    NSString *out = @"";
    if (CFGetTypeID(val) == CFStringGetTypeID()) {
        out = [(__bridge NSString *)val copy];
    }
    CFRelease(val);
    return out;
}

static NSString *ax_copy_title_ui_element_text(AXUIElementRef el) {
    CFTypeRef val = NULL;
    if (AXUIElementCopyAttributeValue(el, kAXTitleUIElementAttribute, &val) != kAXErrorSuccess || !val) {
        return @"";
    }
    NSString *out = @"";
    if (CFGetTypeID(val) == AXUIElementGetTypeID()) {
        AXUIElementRef titleEl = (AXUIElementRef)val;
        out = ax_copy_string(titleEl, kAXTitleAttribute);
        if (out.length == 0) {
            out = ax_copy_string(titleEl, kAXValueAttribute);
        }
    }
    CFRelease(val);
    return out;
}

static BOOL ax_role_allows_value_name(NSString *role) {
    return [role isEqualToString:@"AXStaticText"]
        || [role isEqualToString:@"AXButton"]
        || [role isEqualToString:@"AXMenuItem"]
        || [role isEqualToString:@"AXLink"]
        || [role isEqualToString:@"AXTextField"]
        || [role isEqualToString:@"AXTextArea"]
        || [role isEqualToString:@"AXCell"]
        || [role isEqualToString:@"AXRow"];
}

static BOOL ax_is_named(NSString *name, NSString *role) {
    NSString *trimmed = [name stringByTrimmingCharactersInSet:[NSCharacterSet whitespaceAndNewlineCharacterSet]];
    if (trimmed.length == 0) return NO;
    return [trimmed caseInsensitiveCompare:role ?: @""] != NSOrderedSame;
}

static NSString *ax_truncate_120(NSString *s) {
    NSString *trimmed = [s stringByTrimmingCharactersInSet:[NSCharacterSet whitespaceAndNewlineCharacterSet]];
    if (trimmed.length <= 120) return trimmed;
    NSRange range = [trimmed rangeOfComposedCharacterSequencesForRange:NSMakeRange(0, 120)];
    return [trimmed substringWithRange:range];
}

// E2 conclusion §4 attribute priority:
// AXTitle -> AXDescription -> AXTitleUIElement -> AXHelp -> AXPlaceholderValue -> role-gated AXValue.
static NSString *ax_extract_name(AXUIElementRef el, NSString *role) {
    NSString *candidates[6] = {
        ax_copy_string(el, kAXTitleAttribute),
        ax_copy_string(el, kAXDescriptionAttribute),
        ax_copy_title_ui_element_text(el),
        ax_copy_string(el, kAXHelpAttribute),
        ax_copy_string(el, kAXPlaceholderValueAttribute),
        ax_role_allows_value_name(role) ? ax_copy_string(el, kAXValueAttribute) : @"",
    };
    for (int i = 0; i < 6; i++) {
        if (ax_is_named(candidates[i], role)) {
            return ax_truncate_120(candidates[i]);
        }
    }
    return @"";
}

static BOOL ax_is_secure_role(NSString *role, NSString *subrole) {
    return [role isEqualToString:@"AXSecureTextField"]
        || [subrole isEqualToString:@"AXSecureTextField"];
}

static BOOL ax_copy_rect(AXUIElementRef el, CGRect *outRect) {
    CFTypeRef posVal = NULL;
    CFTypeRef sizeVal = NULL;
    if (AXUIElementCopyAttributeValue(el, kAXPositionAttribute, &posVal) != kAXErrorSuccess || !posVal) {
        return NO;
    }
    if (AXUIElementCopyAttributeValue(el, kAXSizeAttribute, &sizeVal) != kAXErrorSuccess || !sizeVal) {
        CFRelease(posVal);
        return NO;
    }
    CGPoint pt = CGPointZero;
    CGSize sz = CGSizeZero;
    BOOL ok = CFGetTypeID(posVal) == AXValueGetTypeID()
        && CFGetTypeID(sizeVal) == AXValueGetTypeID()
        && AXValueGetValue((AXValueRef)posVal, kAXValueTypeCGPoint, &pt)
        && AXValueGetValue((AXValueRef)sizeVal, kAXValueTypeCGSize, &sz)
        && sz.width >= 0.0 && sz.height >= 0.0;
    CFRelease(posVal);
    CFRelease(sizeVal);
    if (ok && outRect) {
        *outRect = CGRectMake(pt.x, pt.y, sz.width, sz.height);
    }
    return ok;
}

static BOOL ax_clip_rect(CGRect raw, CGRect winBounds, BOOL hasWin, CGRect *out) {
    CGRect r = hasWin ? CGRectIntersection(raw, winBounds) : raw;
    if (CGRectIsNull(r) || CGRectIsEmpty(r) || r.size.width <= 0.0 || r.size.height <= 0.0) {
        return NO;
    }
    if (out) *out = r;
    return YES;
}

static NSString *ax_role_to_english(NSString *role) {
    if ([role isEqualToString:@"AXButton"]) return @"Button";
    if ([role isEqualToString:@"AXTextField"] || [role isEqualToString:@"AXTextArea"] ||
        [role isEqualToString:@"AXSecureTextField"]) return @"Edit";
    if ([role isEqualToString:@"AXCheckBox"]) return @"CheckBox";
    if ([role isEqualToString:@"AXRadioButton"]) return @"RadioButton";
    if ([role isEqualToString:@"AXPopUpButton"] || [role isEqualToString:@"AXComboBox"]) return @"ComboBox";
    if ([role isEqualToString:@"AXLink"]) return @"Hyperlink";
    if ([role isEqualToString:@"AXMenuItem"]) return @"MenuItem";
    if ([role isEqualToString:@"AXMenu"]) return @"Menu";
    if ([role isEqualToString:@"AXMenuBar"]) return @"MenuBar";
    if ([role isEqualToString:@"AXTab"]) return @"TabItem";
    if ([role isEqualToString:@"AXTabGroup"]) return @"Tab";
    if ([role isEqualToString:@"AXStaticText"]) return @"Text";
    if ([role isEqualToString:@"AXList"]) return @"List";
    if ([role isEqualToString:@"AXTable"]) return @"Table";
    if ([role isEqualToString:@"AXOutline"]) return @"Tree";
    if ([role isEqualToString:@"AXRow"]) return @"ListItem";
    if ([role isEqualToString:@"AXToolbar"]) return @"ToolBar";
    if ([role isEqualToString:@"AXImage"]) return @"Image";
    if ([role isEqualToString:@"AXWindow"]) return @"Window";
    if ([role isEqualToString:@"AXGroup"]) return @"Group";
    if ([role hasPrefix:@"AX"] && role.length > 2) return [role substringFromIndex:2];
    return role.length > 0 ? role : @"Unknown";
}

int lumen_mac_ax_probe_point(
    double lx,
    double ly,
    double win_x,
    double win_y,
    double win_w,
    double win_h,
    LumenMacAxResult *out
) {
    // Returns 1 on success, 0 for "no element at point", otherwise the negative
    // AXError code (e.g. kAXErrorAPIDisabled = -25211) so callers can tell an
    // unresponsive app or a revoked permission apart from a plain miss.
    if (!out) return kAXErrorFailure;
    memset(out, 0, sizeof(*out));
    if (!AXIsProcessTrusted()) return kAXErrorAPIDisabled;

    if (win_w <= 0.0 || win_h <= 0.0) {
        // Require valid window bounds so AX never skips CGRectIntersection and
        // leaks unclipped Terminal scrollback geometry.
        return 0;
    }
    @autoreleasepool {
        mach_timebase_info_data_t tb;
        mach_timebase_info(&tb);
        uint64_t t0 = mach_continuous_time();

        AXUIElementRef sys = AXUIElementCreateSystemWide();
        AXUIElementRef hit = NULL;
        AXError err = AXUIElementCopyElementAtPosition(sys, (float)lx, (float)ly, &hit);
        CFRelease(sys);
        if (err != kAXErrorSuccess || !hit) {
            // `hit` is undefined on failure per documentation: release if the system set it.
            if (hit) CFRelease(hit);
            return (err == kAXErrorSuccess) ? 0 : (int)err;
        }

        BOOL hasWin = (win_w > 0.0 && win_h > 0.0);
        CGRect winRect = CGRectMake(win_x, win_y, win_w, win_h);

        pid_t pid = 0;
        AXUIElementGetPid(hit, &pid);
        NSString *role = ax_copy_string(hit, kAXRoleAttribute);
        NSString *subrole = ax_copy_string(hit, kAXSubroleAttribute);
        BOOL isPassword = ax_is_secure_role(role, subrole);

        NSString *name = @"";
        NSString *identifier = @"";
        uint8_t depth = 0;
        CGRect chosenRect = CGRectZero;
        BOOL hasChosenRect = NO;
        CGRect rawRect = CGRectZero;
        if (ax_copy_rect(hit, &rawRect)) {
            hasChosenRect = ax_clip_rect(rawRect, winRect, hasWin, &chosenRect);
        }

        if (!isPassword) {
            name = ax_extract_name(hit, role);
            identifier = ax_copy_string(hit, kAXIdentifierAttribute);
        }

        // Always walk <=2 ancestors to enforce password redaction even when hit is named,
        // capture direct parent rect for small-control lift, and promote unnamed hits.
        CGRect parentClipped = CGRectZero;
        BOOL hasParentClipped = NO;
        AXUIElementRef current = (AXUIElementRef)CFRetain(hit);
        for (uint8_t hop = 1; hop <= 2; hop++) {
            CFTypeRef parentVal = NULL;
            if (AXUIElementCopyAttributeValue(current, kAXParentAttribute, &parentVal) != kAXErrorSuccess || !parentVal) {
                break;
            }
            if (CFGetTypeID(parentVal) != AXUIElementGetTypeID()) {
                CFRelease(parentVal);
                break;
            }
            AXUIElementRef parent = (AXUIElementRef)parentVal;
            if (hop == 1) {
                CGRect pRaw = CGRectZero;
                if (ax_copy_rect(parent, &pRaw)) {
                    hasParentClipped = ax_clip_rect(pRaw, winRect, hasWin, &parentClipped);
                }
            }
            NSString *pRole = ax_copy_string(parent, kAXRoleAttribute);
            NSString *pSub = ax_copy_string(parent, kAXSubroleAttribute);
            if (ax_is_secure_role(pRole, pSub)) {
                isPassword = YES;
                name = @"";
                identifier = @"";
                CFRelease(current);
                current = parent;
                break;
            }
            if (!isPassword && !ax_is_named(name, role)) {
                NSString *pName = ax_extract_name(parent, pRole);
                if (ax_is_named(pName, pRole)) {
                    name = pName;
                    role = pRole;
                    identifier = ax_copy_string(parent, kAXIdentifierAttribute);
                    depth = hop;
                    CGRect pRaw = CGRectZero;
                    if (ax_copy_rect(parent, &pRaw)) {
                        CGRect pClip = CGRectZero;
                        if (ax_clip_rect(pRaw, winRect, hasWin, &pClip)) {
                            chosenRect = pClip;
                            hasChosenRect = YES;
                        }
                    }
                }
            }
            CFRelease(current);
            current = parent;
        }
        CFRelease(current);
        CFRelease(hit);

        uint64_t elapsedTicks = mach_continuous_time() - t0;
        uint64_t queryUs = (tb.denom > 0) ? ((elapsedTicks * tb.numer) / (tb.denom * 1000ULL)) : 0;

        out->ok = 1;
        out->is_password = isPassword ? 1 : 0;
        out->pid = (uint32_t)(pid > 0 ? pid : 0);
        out->depth = depth;
        out->has_rect = hasChosenRect ? 1 : 0;
        if (hasChosenRect) {
            out->elem_x = chosenRect.origin.x;
            out->elem_y = chosenRect.origin.y;
            out->elem_w = chosenRect.size.width;
            out->elem_h = chosenRect.size.height;
        }
        out->has_parent_rect = hasParentClipped ? 1 : 0;
        if (hasParentClipped) {
            out->parent_x = parentClipped.origin.x;
            out->parent_y = parentClipped.origin.y;
            out->parent_w = parentClipped.size.width;
            out->parent_h = parentClipped.size.height;
        }
        if (!isPassword) {
            lumen_cap_copy_cstr(out->name, sizeof(out->name), name, "");
            lumen_cap_copy_cstr(out->identifier, sizeof(out->identifier), identifier, "");
        }
        lumen_cap_copy_cstr(out->role, sizeof(out->role), role, "");
        lumen_cap_copy_cstr(out->role_name, sizeof(out->role_name), ax_role_to_english(role), "Unknown");
        out->query_us = queryUs;
        return 1;
    }
}
