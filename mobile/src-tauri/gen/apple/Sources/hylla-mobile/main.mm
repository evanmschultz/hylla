#include "bindings/bindings.h"

#import <UIKit/UIKit.h>
#import <objc/runtime.h>

// Tao 0.37.1 installs this delegate before UIApplicationMain. On upgrade,
// recheck registration time, both method signatures, whether connect_scene
// now dispatches URLs, and the warm parser's raw URL error log (c24a7475).
// A native callback, not an IPC channel: no webview gets the offer secret.
using Deliver = void (*)(const char *, size_t);
using Connect = void (*)(id, SEL, UIScene *, UISceneSession *, UISceneConnectionOptions *);
using Open = void (*)(id, SEL, UIScene *, NSSet<UIOpenURLContext *> *);

static bool ownContext(UIOpenURLContext *context, NSString *scheme, Deliver deliver) {
    NSString *actual = context.URL.scheme;
    if (!actual || [actual caseInsensitiveCompare:scheme] != NSOrderedSame) return false;
    // Never forward even a malformed own-scheme URL to Tao's logging parser.
    if ([context.options.sourceApplication isEqualToString:NSBundle.mainBundle.bundleIdentifier]) return true;
    NSString *text = context.URL.absoluteString;
    NSUInteger length = [text lengthOfBytesUsingEncoding:NSUTF8StringEncoding];
    if (length && length <= 2331) deliver(text.UTF8String, length);
    return true;
}

extern "C" void hylla_install_scene_urls(const char *name, Deliver deliver) {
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
