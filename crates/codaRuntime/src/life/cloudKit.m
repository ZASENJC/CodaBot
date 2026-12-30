// 两个主应用共用的 CloudKit C ABI。Rust 持有会话并决定授权、修订和重放。
#import <CloudKit/CloudKit.h>
#import <Foundation/Foundation.h>
#import <TargetConditionals.h>
#import <dispatch/dispatch.h>

static NSString *const servicesKey = @"com.apple.developer.icloud-services";
static NSString *const containersKey = @"com.apple.developer.icloud-container-identifiers";
static NSString *const environmentKey = @"com.apple.developer.icloud-container-environment";
static NSString *const itemType = @"CodaLifeItem";

#if TARGET_OS_OSX
#import <Security/SecTask.h>

static NSDictionary *signedEntitlements(void) {
    SecTaskRef task = SecTaskCreateFromSelf(NULL);
    if (!task) return nil;
    NSArray *keys = @[servicesKey, containersKey, environmentKey];
    NSDictionary *values = CFBridgingRelease(
        SecTaskCopyValuesForEntitlements(task, (__bridge CFArrayRef)keys, NULL));
    CFRelease(task);
    return values;
}
#else
#import <mach-o/loader.h>

// iOS 只读系统已装载的主应用对应的 arm64 签名。仅取属性列表槽，缺失时关闭能力。
static NSUInteger signatureWord(NSData *image, NSUInteger offset) {
    uint32_t value;
    [image getBytes:&value range:NSMakeRange(offset, sizeof(value))];
    return CFSwapInt32BigToHost(value);
}

static NSDictionary *signedEntitlements(void) {
    NSData *image = [NSData dataWithContentsOfURL:NSBundle.mainBundle.executableURL
                                          options:NSDataReadingMappedAlways error:NULL];
    struct mach_header_64 header;
    if (image.length < sizeof(header)) return nil;
    [image getBytes:&header length:sizeof(header)];
    if (header.magic != MH_MAGIC_64 || header.sizeofcmds > image.length - sizeof(header)) return nil;
    NSUInteger end = sizeof(header) + header.sizeofcmds;
    NSUInteger offset = sizeof(header);
    while (offset + sizeof(struct load_command) <= end) {
        struct load_command command;
        [image getBytes:&command range:NSMakeRange(offset, sizeof(command))];
        if (command.cmdsize < sizeof(command) || offset + command.cmdsize > end) return nil;
        if (command.cmd == LC_CODE_SIGNATURE) {
            struct linkedit_data_command signature;
            if (command.cmdsize < sizeof(signature)) return nil;
            [image getBytes:&signature range:NSMakeRange(offset, sizeof(signature))];
            NSUInteger base = signature.dataoff;
            if (base + signature.datasize > image.length || signature.datasize < 12
                || signatureWord(image, base) != 0xfade0cc0) return nil;
            NSUInteger size = signatureWord(image, base + 4);
            NSUInteger count = signatureWord(image, base + 8);
            if (size > signature.datasize || 12 + count * 8 > size) return nil;
            for (NSUInteger i = 0; i < count; ++i) {
                NSUInteger entry = base + 12 + i * 8;
                if (signatureWord(image, entry) != 5) continue;
                NSUInteger slot = signatureWord(image, entry + 4);
                if (slot + 8 > size || signatureWord(image, base + slot) != 0xfade7171) return nil;
                NSUInteger length = signatureWord(image, base + slot + 4);
                if (length < 8 || slot + length > size) return nil;
                NSData *plist = [image subdataWithRange:NSMakeRange(base + slot + 8, length - 8)];
                return [NSPropertyListSerialization propertyListWithData:plist
                    options:NSPropertyListImmutable format:NULL error:NULL];
            }
            return nil;
        }
        offset += command.cmdsize;
    }
    return nil;
}
#endif

static NSString *signedEnvironment(NSString *container) {
    static NSDictionary *values;
    static dispatch_once_t once;
    dispatch_once(&once, ^{
        @try {
            values = signedEntitlements();
        } @catch (NSException *exception) {
            values = nil;
        }
    });
    if (![values isKindOfClass:NSDictionary.class]) return nil;
    NSArray *services = values[servicesKey];
    NSArray *containers = values[containersKey];
    NSString *environment = values[environmentKey];
    if (![services isKindOfClass:NSArray.class] || ![services containsObject:@"CloudKit"]
        || ![containers isKindOfClass:NSArray.class] || ![containers containsObject:container]
        || (![environment isEqual:@"Development"] && ![environment isEqual:@"Production"])) return nil;
    return environment;
}

static uint16_t cloudStatus(NSError *error) {
    if (![error.domain isEqualToString:CKErrorDomain]) return 503;
    if (error.code == CKErrorPartialFailure) {
        NSDictionary *failures = error.userInfo[CKPartialErrorsByItemIDKey];
        if (failures.count != 1) return 503;
        error = failures.allValues.firstObject;
        if (![error.domain isEqualToString:CKErrorDomain]) return 503;
    }
    switch (error.code) {
        case CKErrorNotAuthenticated: return 401;
        case CKErrorPermissionFailure: return 403;
        case CKErrorUnknownItem: return 404;
        case CKErrorServerRecordChanged: return 409;
        case CKErrorZoneNotFound: return 410;
        case CKErrorQuotaExceeded: return 507;
        default: return 503;
    }
}

static NSDictionary *metadata(CKRecord *record) {
    NSString *key = record[@"lifeId"];
    NSString *revision = record[@"lifeRevision"];
    NSNumber *deleted = record[@"lifeDeleted"];
    NSNumber *size = record[@"lifeSize"];
    if (![record.recordType isEqualToString:itemType] || ![record.recordID.recordName isEqual:key]
        || ![revision isKindOfClass:NSString.class] || ![size isKindOfClass:NSNumber.class]
        || ![deleted isKindOfClass:NSNumber.class] || (![deleted isEqual:@0] && ![deleted isEqual:@1])) {
        return nil;
    }
    return @{@"id": key, @"revision": revision, @"deleted": @(deleted.boolValue), @"size": size};
}

typedef void (*LifeReply)(void *, uint16_t, const uint8_t *, size_t);
typedef NS_ENUM(uint8_t, LifeOperation) {
    lifeIdentity, lifeList, lifeFetch, lifeContent, lifeCreateZone, lifeSave, lifeMetadata
};

@interface CodaLifeSession : NSObject
- (instancetype)initWithConfig:(NSDictionary *)config callback:(LifeReply)callback;
- (void)perform:(LifeOperation)operation bytes:(const uint8_t *)bytes length:(size_t)length context:(void *)context;
- (void)close;
@end

@implementation CodaLifeSession {
    NSDictionary *requestConfig;
    NSString *environmentName;
    CKContainer *cloudContainer;
    CKRecordZoneID *recordZone;
    CKRecord *currentRecord;
    CKDatabaseOperation *activeOperation;
    LifeReply sendReply;
    void *pendingContext;
    BOOL closed;
}

- (instancetype)initWithConfig:(NSDictionary *)config callback:(LifeReply)callback {
    self = [super init];
    if (!self) return nil;
    environmentName = signedEnvironment(config[@"container"]);
    if (!environmentName) return nil;
    requestConfig = config;
    sendReply = callback;
    [NSNotificationCenter.defaultCenter addObserver:self selector:@selector(accountChanged:)
        name:CKAccountChangedNotification object:nil];
    cloudContainer = [CKContainer containerWithIdentifier:config[@"container"]];
    return cloudContainer ? self : nil;
}

- (void)finish:(uint16_t)status data:(NSData *)data {
    @synchronized (self) {
        if (!pendingContext) return;
        void *context = pendingContext;
        pendingContext = NULL;
        activeOperation = nil;
        sendReply(context, status, data.bytes, data.length);
    }
}

- (void)finishJSON:(NSDictionary *)object {
    NSData *data = object ? [NSJSONSerialization dataWithJSONObject:object options:0 error:NULL] : nil;
    [self finish:data ? 200 : 503 data:data];
}

- (void)close {
    CKDatabaseOperation *operation;
    @synchronized (self) {
        if (closed) return;
        closed = YES;
        operation = activeOperation;
        [self finish:401 data:nil];
    }
    [NSNotificationCenter.defaultCenter removeObserver:self];
    [operation cancel];
}

- (void)accountChanged:(NSNotification *)notification {
    [self close];
}

- (void)submit:(CKDatabaseOperation *)operation {
    CKOperationConfiguration *config = [CKOperationConfiguration new];
    config.timeoutIntervalForRequest = 30;
    config.timeoutIntervalForResource = 100;
    operation.configuration = config;
    @synchronized (self) {
        if (closed) return;
        activeOperation = operation;
        [cloudContainer.privateCloudDatabase addOperation:operation];
    }
}

- (void)identity {
    [cloudContainer accountStatusWithCompletionHandler:^(CKAccountStatus status, NSError *error) {
        if (error || status != CKAccountStatusAvailable) {
            [self finish:status == CKAccountStatusNoAccount ? 401 : cloudStatus(error) data:nil];
            return;
        }
        @try {
            @synchronized (self) {
                if (self->closed) return;
            }
            [self->cloudContainer fetchUserRecordIDWithCompletionHandler:^(CKRecordID *user, NSError *failure) {
                @try {
                    NSString *owner = user.recordName;
                    if (failure || !owner.length || [owner isEqualToString:CKCurrentUserDefaultName]) {
                        [self finish:cloudStatus(failure) data:nil];
                        return;
                    }
                    // 显式绑定本次私有库的实际拥有者，换号后仍不能把写入解析到新的默认用户。
                    NSString *scope = self->requestConfig[@"scope"];
                    if (scope && !self->recordZone) {
                        NSString *name = [@"CodaLife." stringByAppendingString:scope];
                        self->recordZone = [[CKRecordZoneID alloc] initWithZoneName:name ownerName:owner];
                    }
                    if (self->recordZone && ![self->recordZone.ownerName isEqualToString:owner]) {
                        [self close];
                        return;
                    }
                    NSArray *identity = @[self->requestConfig[@"container"], self->environmentName, owner];
                    NSData *data = [NSJSONSerialization dataWithJSONObject:identity options:0 error:NULL];
                    [self finish:data ? 200 : 503 data:data];
                } @catch (NSException *exception) {
                    [self finish:503 data:nil];
                }
            }];
        } @catch (NSException *exception) {
            [self finish:503 data:nil];
        }
    }];
}

- (void)list:(CKQueryCursor *)cursor {
    NSString *after = requestConfig[@"cursor"];
    CKQueryOperation *operation;
    if (cursor) {
        operation = [[CKQueryOperation alloc] initWithCursor:cursor];
    } else {
        NSPredicate *predicate = [NSPredicate predicateWithFormat:@"lifePrefix >= %@", requestConfig[@"prefix"]];
        CKQuery *query = [[CKQuery alloc] initWithRecordType:itemType predicate:predicate];
        query.sortDescriptors = @[[NSSortDescriptor sortDescriptorWithKey:@"lifeId" ascending:YES]];
        operation = [[CKQueryOperation alloc] initWithQuery:query];
        operation.zoneID = recordZone;
    }
    operation.desiredKeys = @[@"lifeId", @"lifeRevision", @"lifeDeleted", @"lifeSize"];
    operation.resultsLimit = 256;
    NSMutableArray *items = [NSMutableArray array];
    __block uint16_t failure = 0;
    void (^collect)(CKRecordID *, CKRecord *, NSError *) = ^(CKRecordID *key, CKRecord *record, NSError *error) {
        @try {
            NSDictionary *item = metadata(record);
            if (error || !item || ![key.recordName isEqual:item[@"id"]]) {
                failure = cloudStatus(error);
            } else if ([key.recordName compare:after options:NSLiteralSearch] == NSOrderedDescending) {
                [items addObject:item];
            }
        } @catch (NSException *exception) {
            failure = 503;
        }
    };
    if (@available(macOS 12.0, iOS 15.0, *)) {
        operation.recordMatchedBlock = collect;
    } else {
        operation.recordFetchedBlock = ^(CKRecord *record) {
            collect(record.recordID, record, nil);
        };
    }
    operation.queryCompletionBlock = ^(CKQueryCursor *next, NSError *error) {
        @try {
            if (error || failure) {
                uint16_t status = failure ?: cloudStatus(error);
                if (status == 410 && (failure || cursor || items.count)) status = 409;
                [self finish:status data:nil];
            } else if (next && !items.count) {
                // 同前缀记录可能占满一页，继续服务端游标，直到越过完整 id。
                [self list:next];
            } else {
                [self finishJSON:@{@"items": items, @"more": next ? @YES : @NO}];
            }
        } @catch (NSException *exception) {
            [self finish:503 data:nil];
        }
    };
    [self submit:operation];
}

- (CKRecordID *)recordID {
    return [[CKRecordID alloc] initWithRecordName:requestConfig[@"id"] zoneID:recordZone];
}

- (void)fetch:(BOOL)metadataOnly {
    currentRecord = nil;
    CKFetchRecordsOperation *operation = [[CKFetchRecordsOperation alloc] initWithRecordIDs:@[self.recordID]];
    // 覆盖或删除前只核对当前修订和变更标签。
    if (metadataOnly) {
        operation.desiredKeys = @[@"lifeId", @"lifeRevision", @"lifeDeleted", @"lifeSize"];
    }
    operation.fetchRecordsCompletionBlock = ^(NSDictionary<CKRecordID *, CKRecord *> *records, NSError *error) {
        @try {
            if (error) {
                [self finish:cloudStatus(error) data:nil];
                return;
            }
            CKRecord *record = records.allValues.firstObject;
            if (records.count != 1 || !record.recordChangeTag.length
                || ![record.recordID.zoneID.zoneName isEqual:self->recordZone.zoneName]
                || ([record[@"lifeDeleted"] isEqual:@1] && (record[@"lifeAsset"] || record[@"lifeData"]))) {
                [self finish:503 data:nil];
                return;
            }
            self->currentRecord = record;
            [self finishJSON:metadata(record)];
        } @catch (NSException *exception) {
            [self finish:503 data:nil];
        }
    };
    [self submit:operation];
}

- (void)content {
    NSData *data;
    if ([requestConfig[@"scope"] isEqual:@"attachments"]) {
        CKAsset *asset = currentRecord[@"lifeAsset"];
        if (![asset isKindOfClass:CKAsset.class] || !asset.fileURL.isFileURL) {
            [self finish:503 data:nil];
            return;
        }
        NSFileHandle *file = [NSFileHandle fileHandleForReadingFromURL:asset.fileURL error:NULL];
        NSUInteger size = [(NSNumber *)currentRecord[@"lifeSize"] unsignedIntegerValue];
        data = [file readDataOfLength:size + 1];
        [file closeAndReturnError:NULL];
    } else {
        data = currentRecord[@"lifeData"];
    }
    if (![data isKindOfClass:NSData.class]) {
        [self finish:503 data:nil];
        return;
    }
    [self finish:200 data:data];
}

- (void)createZone {
    CKRecordZone *zone = [[CKRecordZone alloc] initWithZoneID:recordZone];
    CKModifyRecordZonesOperation *operation = [[CKModifyRecordZonesOperation alloc]
        initWithRecordZonesToSave:@[zone] recordZoneIDsToDelete:nil];
    operation.modifyRecordZonesCompletionBlock = ^(NSArray *saved, NSArray *deleted, NSError *error) {
        [self finish:error ? cloudStatus(error) : (saved.count == 1 ? 200 : 503) data:nil];
    };
    [self submit:operation];
}

- (void)save:(NSData *)input {
    CKRecord *record = currentRecord ?: [[CKRecord alloc] initWithRecordType:itemType recordID:self.recordID];
    record[@"lifeId"] = requestConfig[@"id"];
    record[@"lifePrefix"] = requestConfig[@"prefix"];
    record[@"lifeRevision"] = requestConfig[@"revision"];
    record[@"lifeSize"] = requestConfig[@"size"];
    BOOL deleted = [requestConfig[@"deleted"] boolValue];
    record[@"lifeDeleted"] = deleted ? @1 : @0;
    record[@"lifeData"] = nil;
    record[@"lifeAsset"] = nil;
    if (!deleted && [requestConfig[@"scope"] isEqual:@"attachments"]) {
        NSString *path = [[NSString alloc] initWithData:input encoding:NSUTF8StringEncoding];
        record[@"lifeAsset"] = [[CKAsset alloc] initWithFileURL:[NSURL fileURLWithPath:path]];
    } else if (!deleted) {
        record[@"lifeData"] = input;
    }
    CKModifyRecordsOperation *operation = [[CKModifyRecordsOperation alloc]
        initWithRecordsToSave:@[record] recordIDsToDelete:nil];
    operation.atomic = YES;
    operation.savePolicy = CKRecordSaveIfServerRecordUnchanged;
    operation.modifyRecordsCompletionBlock = ^(NSArray<CKRecord *> *saved, NSArray *removed, NSError *error) {
        if (error) {
            uint16_t status = cloudStatus(error);
            [self finish:status == 404 ? 409 : status data:nil];
        } else {
            [self finish:saved.count == 1 && saved.firstObject.recordChangeTag.length ? 200 : 503 data:nil];
        }
    };
    [self submit:operation];
}

- (void)perform:(LifeOperation)operation bytes:(const uint8_t *)bytes length:(size_t)length context:(void *)context {
    @synchronized (self) {
        if (closed) {
            sendReply(context, 401, NULL, 0);
            return;
        }
        pendingContext = context;
    }
    @try {
        switch (operation) {
            case lifeIdentity: [self identity]; break;
            case lifeList: [self list:nil]; break;
            case lifeFetch: [self fetch:NO]; break;
            case lifeMetadata: [self fetch:YES]; break;
            case lifeContent: {
                dispatch_async(dispatch_get_global_queue(QOS_CLASS_UTILITY, 0), ^{
                    @try {
                        [self content];
                    } @catch (NSException *exception) {
                        [self finish:503 data:nil];
                    }
                });
                break;
            }
            case lifeCreateZone: [self createZone]; break;
            case lifeSave: [self save:[NSData dataWithBytes:bytes length:length]]; break;
            default: [self finish:503 data:nil]; break;
        }
    } @catch (NSException *exception) {
        [self finish:503 data:nil];
    }
}
@end

void *codaLifeOpen(const uint8_t *config, size_t length, LifeReply callback) {
    @autoreleasepool {
        @try {
            NSData *input = [NSData dataWithBytes:config length:length];
            NSDictionary *settings = [NSJSONSerialization JSONObjectWithData:input options:0 error:NULL];
            CodaLifeSession *session = [[CodaLifeSession alloc] initWithConfig:settings callback:callback];
            return (__bridge_retained void *)session;
        } @catch (NSException *exception) {
            return NULL;
        }
    }
}

void codaLifePerform(void *handle, uint8_t operation, const uint8_t *bytes, size_t length, void *context) {
    @autoreleasepool {
        CodaLifeSession *session = (__bridge CodaLifeSession *)handle;
        [session perform:operation bytes:bytes length:length context:context];
    }
}

void codaLifeClose(void *handle) {
    @autoreleasepool {
        CodaLifeSession *session = (__bridge_transfer CodaLifeSession *)handle;
        [session close];
    }
}
