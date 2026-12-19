#include "bindings/bindings.h"

#import <LocalAuthentication/LocalAuthentication.h>
#import <Security/Security.h>
#import <UIKit/UIKit.h>
#import <objc/runtime.h>

// WHY: Skip hides protected matches. A noninteractive context instead returns
// errSecInteractionNotAllowed if matching needs UI. Ask for no secret data.
// https://developer.apple.com/documentation/localauthentication/lacontext/interactionnotallowed
// https://developer.apple.com/documentation/security/ksecuseauthenticationuiskip
extern "C" OSStatus hylla_key_presence(const char *service, const char *account) {
    @autoreleasepool {
        LAContext *context = [LAContext new];
        context.interactionNotAllowed = YES;
        NSDictionary *query = @{
            (__bridge id)kSecClass: (__bridge id)kSecClassGenericPassword,
            (__bridge id)kSecAttrService: [NSString stringWithUTF8String:service],
            (__bridge id)kSecAttrAccount: [NSString stringWithUTF8String:account],
            (__bridge id)kSecAttrSynchronizable: @NO,
            (__bridge id)kSecUseAuthenticationContext: context,
        };
        return SecItemCopyMatching((__bridge CFDictionaryRef)query, nullptr);
    }
}

// Tao 0.37.1 installs this delegate before UIApplicationMain. On upgrade,
// recheck registration time, both method signatures, whether connect_scene
// now dispatches URLs, and the warm parser's raw URL error log (c24a7475).
// A native callback, not an IPC channel: no webview gets the offer secret.
using Deliver = void (*)(const char *, size_t);
using Connect = void (*)(id, SEL, UIScene *, UISceneSession *, UISceneConnectionOptions *);
using Open = void (*)(id, SEL, UIScene *, NSSet<UIOpenURLContext *> *);

static void dismissPair();
static void (*dropPreview)();
static uint64_t currentOffer;

static bool ownContext(UIOpenURLContext *context, NSString *scheme, Deliver deliver) {
    NSString *actual = context.URL.scheme;
    if (!actual || [actual caseInsensitiveCompare:scheme] != NSOrderedSame) return false;
    // Never forward even a malformed own-scheme URL to Tao's logging parser.
    if ([context.options.sourceApplication isEqualToString:NSBundle.mainBundle.bundleIdentifier]) return true;
    NSString *text = context.URL.absoluteString;
    NSUInteger length = [text lengthOfBytesUsingEncoding:NSUTF8StringEncoding];
    currentOffer = 0;
    dismissPair();
    if (length && length <= 2331) deliver(text.UTF8String, length);
    else dropPreview();
    return true;
}

using Decide = void (*)(uint64_t, bool);
static Decide answer;
static UIAlertController *prompt;
static uint64_t showing;

static void finish(uint64_t identifier, bool approved) {
    if (showing != identifier) return;
    showing = 0;
    prompt = nil;
    answer(identifier, approved);
}

extern "C" void hylla_dismiss_pair(uint64_t identifier) {
    dispatch_async(dispatch_get_main_queue(), ^{
        if (currentOffer == identifier) currentOffer = 0;
        if (showing == identifier) dismissPair();
    });
}

extern "C" void hylla_expire_pair(uint64_t identifier, uint64_t seconds) {
    // Called synchronously from scene delivery on the main queue. Sleep and
    // clock changes cannot extend both deadlines. Only the first one acts.
    currentOffer = identifier;
    dispatch_block_t expire = ^{
        if (currentOffer != identifier) return;
        currentOffer = 0;
        if (showing == identifier) dismissPair();
        else if (answer) answer(identifier, false);
    };
    dispatch_after(dispatch_walltime(nullptr, seconds * NSEC_PER_SEC), dispatch_get_main_queue(), expire);
    dispatch_after(dispatch_time(DISPATCH_TIME_NOW, seconds * NSEC_PER_SEC), dispatch_get_main_queue(), expire);
}

extern "C" void hylla_prompt_pair(uint64_t identifier, const char *text) {
    NSString *details = [NSString stringWithUTF8String:text];
    dispatch_async(dispatch_get_main_queue(), ^{
        if (!answer || identifier != currentOffer) return;
        UIViewController *presenter = nil;
        for (UIScene *scene in UIApplication.sharedApplication.connectedScenes) {
            if (scene.activationState != UISceneActivationStateForegroundActive ||
                ![scene isKindOfClass:UIWindowScene.class]) continue;
            presenter = ((UIWindowScene *)scene).keyWindow.rootViewController;
            if (presenter) break;
        }
        if (!presenter.view.window || presenter.presentedViewController || prompt) {
            answer(identifier, false);
            return;
        }
        showing = identifier;
        prompt = [UIAlertController alertControllerWithTitle:@"Pair with this computer?"
            message:details preferredStyle:UIAlertControllerStyleAlert];
        [prompt addAction:[UIAlertAction actionWithTitle:@"Cancel" style:UIAlertActionStyleCancel
            handler:^(UIAlertAction *) { finish(identifier, false); }]];
        [prompt addAction:[UIAlertAction actionWithTitle:@"Pair" style:UIAlertActionStyleDefault
            handler:^(UIAlertAction *) { finish(identifier, true); }]];
        [presenter presentViewController:prompt animated:YES completion:nil];
    });
}

static void dismissPair() {
    if (!prompt) return;
    [prompt dismissViewControllerAnimated:NO completion:nil];
    finish(showing, false);
}

extern "C" void hylla_install_scene_urls(const char *name, Deliver deliver, Decide decide,
                                         void (*background)()) {
    NSString *scheme = [NSString stringWithUTF8String:name];
    Class cls = NSClassFromString(@"TaoSceneDelegate");
    SEL cold = @selector(scene:willConnectToSession:options:);
    SEL warm = @selector(scene:openURLContexts:);
    Method connect = class_getInstanceMethod(cls, cold);
    Method open = class_getInstanceMethod(cls, warm);
    if (!cls || !connect || !open || !scheme.length) {
        NSLog(@"Camera pairing disabled: missing %@", !cls ? @"TaoSceneDelegate" :
              !connect ? NSStringFromSelector(cold) : !open ? NSStringFromSelector(warm) : @"scheme");
        return;
    }
    answer = decide;
    dropPreview = background;
    // Registered once for the life of the app. Drop even an unshown preview.
    [NSNotificationCenter.defaultCenter addObserverForName:UIApplicationDidEnterBackgroundNotification
        object:nil queue:nil usingBlock:^(NSNotification *) {
            currentOffer = 0;
            background();
            dismissPair();
        }];
    Connect originalConnect = (Connect)method_getImplementation(connect);
    Open originalOpen = (Open)method_getImplementation(open);
    IMP onConnect = imp_implementationWithBlock(^(id receiver, UIScene *scene,
                                                  UISceneSession *session, UISceneConnectionOptions *options) {
        originalConnect(receiver, cold, scene, session, options);
        for (UIOpenURLContext *context in options.URLContexts) ownContext(context, scheme, deliver);
    });
    IMP onOpen = imp_implementationWithBlock(^(id receiver, UIScene *scene, NSSet<UIOpenURLContext *> *contexts) {
        NSSet *others = [contexts objectsPassingTest:^BOOL(UIOpenURLContext *context, BOOL *) {
            return !ownContext(context, scheme, deliver);
        }];
        if (others.count) originalOpen(receiver, warm, scene, others);
    });
    method_setImplementation(connect, onConnect);
    method_setImplementation(open, onOpen);
}

int main(int argc, char * argv[]) {
	ffi::start_app();
	return 0;
}
